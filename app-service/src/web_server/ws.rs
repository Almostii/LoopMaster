//! WebSocket 实时通道（Phase 2 子任务 2 + Phase 6.3 监听信令）。
//!
//! 协议见 `Doc/Web控制台/2026-08-31-Web控制台DTO与可信设备模型冻结.md` §1：
//! - 上行：JSON 控制指令（`set_send_gain` / `set_send_muted` / `set_send_enabled` /
//!   `add_send`），每条必须收到含相同 `seq` 的 `ack`/`error`；同一连接内重复
//!   `seq` 幂等（直接回旧响应，不重复应用）；
//! - 下行：连接即下发 `initial_state` 全量快照（含 `state_revision`）；之后按
//!   原型频率（默认 30Hz）广播二进制 meter 帧（帧类型 `0x01`，见方案 2 §4.2）；
//! - 客户端检测 revision 跳变后必须重新拉取全量快照（broadcast 允许慢消费者丢消息）。
//!
//! Phase 6.3 监听信令（任务书 S2-1~S2-5）：
//! - 上行 action：`monitor_start{bus_id,client_request_id}` / `webrtc_offer{peer_id,sdp}` /
//!   `webrtc_ice_candidate{peer_id,candidate}` / `monitor_stop{peer_id}`，
//!   沿用 seq 幂等与 ack/error 契约（错误额外带结构化 `code`）；
//! - 下行事件：`webrtc_answer{peer_id,sdp}` / `webrtc_ice_candidate{peer_id,candidate}`；
//! - `peer_id` 绑定当前连接；连接断开/吊销/服务停止时回收全部 PeerConnection；
//! - SDP/ICE 内容不落日志（S2-5）。

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{
    ws::{Message, WebSocket, WebSocketUpgrade},
    ConnectInfo, State,
};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::{broadcast, mpsc};

use loopmaster_audio_core::{
    BusId, SendId, SendSpec, SinkKind, SourceId, SourceKind, INTERNAL_SAMPLE_RATE,
};
use rtc::peer_connection::transport::RTCIceCandidateInit;

use crate::route::RouteEdit;
use crate::state::StateHub;
use crate::web_server::auth::{
    extract_cookie, AuthError, AuthState, DeviceSummary, COOKIE_MAX_AGE, COOKIE_NAME,
};
use crate::web_server::monitor::MonitorService;

/// 控制消息 `seq` 幂等缓存上限（超出后淘汰最旧，防止无限增长）。
const MAX_SEQ_CACHE: usize = 512;
/// 监听信令消息大小上限（S2-1；SDP 实际数 KB，64KB 足够宽裕）。
const MAX_MONITOR_MESSAGE_BYTES: usize = 65_536;
/// 单帧 WebSocket 发送超时：避免半开死连接无限挂起写端。
const WS_SEND_TIMEOUT: Duration = Duration::from_secs(5);
/// 服务端心跳 Ping 间隔：及时探测静默断线的客户端。
const WS_PING_INTERVAL: Duration = Duration::from_secs(30);

async fn send_ws_message(
    sink: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    message: Message,
) -> bool {
    matches!(
        tokio::time::timeout(WS_SEND_TIMEOUT, sink.send(message)).await,
        Ok(Ok(()))
    )
}

/// WebSocket 处理器所需共享状态。
#[derive(Clone)]
pub struct WsState {
    pub hub: Arc<StateHub>,
    pub meter_tx: broadcast::Sender<Vec<u8>>,
    /// 配对与可信设备。
    pub auth: Arc<AuthState>,
    /// 当前服务是否为 HTTPS/WSS（决定 `Secure` Cookie 与凭证策略）。
    pub is_https: bool,
    /// 是否要求配对/可信设备（`StateHub.require_pairing`，运行时可切换）。
    ///
    /// `false`（默认）：局域网内设备直接访问，`/ws` 不做凭证校验（仍校验 Origin）；
    /// `true`：启用 M4 配对流程，`/ws` 只接受已配对设备的凭证 Cookie。
    pub require_pairing: Arc<std::sync::atomic::AtomicBool>,
    /// 6.3 网页端无线监听（peer 生命周期归属本连接）。
    pub monitor: Arc<MonitorService>,
}

/// 实时 + 认证路由（带 `WsState`）。
pub fn ws_router() -> Router<WsState> {
    Router::new()
        .route("/ws", get(ws_handler))
        .route("/api/auth/pair", post(pair_handler))
        .route("/api/auth/session", get(session_handler))
        .route("/api/auth/forget", post(forget_handler))
}

/// WebSocket Upgrade 入口：
/// - 始终校验 Origin（与请求 Host 不匹配返回 403，防跨站 WebSocket 劫持）；
/// - `require_pairing=false`（默认）：不校验凭证，局域网设备直接连接；
/// - `require_pairing=true`：校验可信设备 Cookie（无凭证 401）。
pub async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<WsState>,
    headers: HeaderMap,
) -> Response {
    if !origin_matches_request(&headers, state.is_https) {
        return (StatusCode::FORBIDDEN, "403 Forbidden").into_response();
    }
    let require_pairing = state
        .require_pairing
        .load(std::sync::atomic::Ordering::Relaxed);
    let device = if require_pairing {
        let cookie = extract_cookie(&headers, COOKIE_NAME);
        match state.auth.verify_credential(cookie.as_deref()) {
            Some(device) => Some(device),
            None => return (StatusCode::UNAUTHORIZED, "401 Unauthorized").into_response(),
        }
    } else {
        None
    };
    ws.on_upgrade(move |socket| handle_socket(socket, state, device))
}

/// 单个连接的主循环：先下发快照，再并行走「控制读 + 广播写」。
async fn handle_socket(socket: WebSocket, state: WsState, device: Option<DeviceSummary>) {
    let (mut sink, mut stream) = socket.split();

    // 吊销通知：仅配对模式下有设备；设备被忘记/重置时立即关闭本连接。
    let mut revoke_rx = device.as_ref().map(|device| {
        let (revoke_tx, revoke_rx) = mpsc::channel::<()>(1);
        state.auth.register_connection(&device.id, revoke_tx);
        revoke_rx
    });

    // 连接即下发全量快照。
    let initial = json!({
        "event": "initial_state",
        "data": build_initial_state(&state.hub),
    });
    if !send_ws_message(&mut sink, Message::Text(initial.to_string().into())).await {
        return;
    }

    // 6.3 监听与控制权限：配对模式下要求 permission == "control"，开放访问模式默认允许。
    let monitor_owner = state.monitor.new_owner();
    let control_allowed = device
        .as_ref()
        .map(|device| device.permission == "control")
        .unwrap_or(true); // 开放访问模式与现有控制权限一致（任务书 S2-3）
    let (monitor_event_tx, mut monitor_event_rx) = mpsc::unbounded_channel::<Message>();

    // 控制响应（ack/error）经该通道交给写端，避免读写抢占同一 sink。
    let (out_tx, mut out_rx) = mpsc::channel::<Message>(64);
    let mut seq_cache = SeqCache::default();
    let mut meter_rx = state.meter_tx.subscribe();
    // 权威状态 revision 订阅：跳变时重推 initial_state（实现"revision 跳变 →
    // 重新拉全量快照"，保证多客户端一致）。
    let mut revision_rx = state.hub.subscribe();

    let reader = async {
        while let Some(message) = stream.next().await {
            let message = match message {
                Ok(message) => message,
                Err(_) => break,
            };
            match message {
                Message::Text(text) => {
                    let parsed: Option<ControlMessage> = serde_json::from_str(text.as_str()).ok();
                    let is_monitor = parsed
                        .as_ref()
                        .map(|m| is_monitor_action(&m.action))
                        .unwrap_or(false);
                    let is_preset = parsed
                        .as_ref()
                        .map(|m| m.action == "switch_preset")
                        .unwrap_or(false);
                    if is_monitor {
                        let Some(control) = parsed else {
                            continue;
                        };
                        let Some(response) = handle_monitor_control(
                            &state,
                            monitor_owner,
                            control_allowed,
                            control,
                            &mut seq_cache,
                            &monitor_event_tx,
                        )
                        .await
                        else {
                            continue;
                        };
                        if out_tx.send(Message::Text(response.into())).await.is_err() {
                            break;
                        }
                    } else if is_preset {
                        let Some(control) = parsed else {
                            continue;
                        };
                        let response = handle_switch_preset_control(
                            &state.hub,
                            control_allowed,
                            control,
                            &mut seq_cache,
                        )
                        .await;
                        if out_tx.send(Message::Text(response.into())).await.is_err() {
                            break;
                        }
                    } else if let Some(response) =
                        handle_control(&state.hub, control_allowed, text.as_str(), &mut seq_cache)
                    {
                        if out_tx.send(Message::Text(response.into())).await.is_err() {
                            break;
                        }
                    }
                }
                // Ping 由协议层自动回 Pong；二进制上行在 M2 不做处理。
                Message::Close(_) | Message::Ping(_) | Message::Pong(_) | Message::Binary(_) => {}
            }
        }
    };

    let writer = async {
        let mut ping_interval = tokio::time::interval(WS_PING_INTERVAL);
        ping_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // 首次 tick 立即就绪，先消耗一次，等待完整间隔后再发首帧 Ping。
        ping_interval.tick().await;
        loop {
            tokio::select! {
                out = out_rx.recv() => match out {
                    Some(message) => {
                        if !send_ws_message(&mut sink, message).await {
                            break;
                        }
                    }
                    None => break,
                },
                event = monitor_event_rx.recv() => {
                    // 事件通道关闭只意味着本连接的转发任务结束，不影响主循环。
                    if let Some(message) = event {
                        if !send_ws_message(&mut sink, message).await {
                            break;
                        }
                    }
                },
                frame = meter_rx.recv() => match frame {
                    Ok(data) => {
                        if !send_ws_message(&mut sink, Message::Binary(data.into())).await {
                            break;
                        }
                    }
                    // Lagged：广播被丢弃属预期，客户端按 revision 重拉快照。
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                changed = revision_rx.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    // 在构快照前标记当前版本已读，确保 send().await 期间产生的新 bump 不被吞掉。
                    let _ = revision_rx.borrow_and_update();
                    let snapshot = json!({
                        "event": "initial_state",
                        "data": build_initial_state(&state.hub),
                    });
                    if !send_ws_message(&mut sink, Message::Text(snapshot.to_string().into())).await {
                        break;
                    }
                },
                _ = ping_interval.tick() => {
                    if !send_ws_message(&mut sink, Message::Ping(Vec::new().into())).await {
                        break;
                    }
                },
                _revoked = async {
                    match revoke_rx.as_mut() {
                        Some(rx) => rx.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    // 设备被忘记/重置（配对模式）：立即关闭连接。
                    let _ = send_ws_message(
                        &mut sink,
                        Message::Close(Some(axum::extract::ws::CloseFrame {
                            code: 4001,
                            reason: "revoked".into(),
                        })),
                    )
                    .await;
                    break;
                },
            }
        }
    };

    tokio::select! {
        _ = reader => {}
        _ = writer => {}
    }

    // 连接结束：回收本连接的全部监听 peer（S2-2）。
    state.monitor.close_owner(monitor_owner).await;
}

// ---------------------------------------------------------------------------
// 监听信令（Phase 6.3，任务书 S2-1~S2-5）
// ---------------------------------------------------------------------------

/// 是否为监听信令 action（与既有控制 action 分流处理）。
fn is_monitor_action(action: &str) -> bool {
    matches!(
        action,
        "monitor_start" | "webrtc_offer" | "webrtc_ice_candidate" | "monitor_stop"
    )
}

/// 处理 `switch_preset` 上行控制指令：遵循 seq 幂等与权限校验。
/// 若桌面壳注册了 `PresetSwitchHook`，则经 `spawn_blocking` 执行完整设备重绑与引擎重载。
async fn handle_switch_preset_control(
    hub: &Arc<StateHub>,
    allowed: bool,
    control: ControlMessage,
    cache: &mut SeqCache,
) -> String {
    let seq = control.seq;
    if let Some(cached) = cache.get(&seq) {
        return cached.clone();
    }
    let response = if !allowed {
        json!({
            "seq": seq,
            "error": "rejected",
            "code": "permission_required",
            "message": "当前设备无控制权限",
        })
        .to_string()
    } else if let Some(preset_id) = control.data.get("preset_id").and_then(|v| v.as_str()) {
        let preset_id_owned = preset_id.to_owned();
        let res = if let Some(hook) = hub.preset_switch_hook() {
            let id_for_hook = preset_id_owned.clone();
            tokio::task::spawn_blocking(move || hook(&id_for_hook))
                .await
                .unwrap_or_else(|e| {
                    Err(crate::error::ServiceError::Rejected {
                        reason: e.to_string(),
                    })
                })
        } else {
            hub.select_preset(&preset_id_owned).map(|_| ())
        };
        match res {
            Ok(()) => json!({
                "seq": seq,
                "ack": "switch_preset",
                "preset_id": preset_id_owned,
            })
            .to_string(),
            Err(err) => json!({
                "seq": seq,
                "error": "rejected",
                "code": "preset_switch_failed",
                "message": err.to_string(),
            })
            .to_string(),
        }
    } else {
        json!({
            "seq": seq,
            "error": "rejected",
            "code": "invalid_request",
            "message": "缺少 preset_id",
        })
        .to_string()
    };
    cache.insert(seq, response.clone());
    response
}

/// 处理监听信令 action（seq 幂等与既有控制通道一致）。
///
/// 返回 `Some(response_json)` 作为对上行的应答；下行事件
/// （`webrtc_answer` / `webrtc_ice_candidate`）经 `event_tx` 直送写端。
async fn handle_monitor_control(
    state: &WsState,
    owner: u64,
    allowed: bool,
    control: ControlMessage,
    cache: &mut SeqCache,
    event_tx: &mpsc::UnboundedSender<Message>,
) -> Option<String> {
    let seq = control.seq;
    // 幂等：重复 seq 直接回放缓存响应（S2-1，与控制通道同契约）。
    if let Some(cached) = cache.get(&seq) {
        return Some(cached.clone());
    }
    let response = handle_monitor_action_inner(state, owner, allowed, &control, event_tx).await;
    let response = match response {
        Ok(response) => response,
        Err((code, message)) => json!({
            "seq": seq,
            "error": "rejected",
            "code": code,
            "message": message,
        })
        .to_string(),
    };
    cache.insert(seq, response.clone());
    Some(response)
}

/// 监听信令动作实现。`Err((code, message))` 为结构化错误。
async fn handle_monitor_action_inner(
    state: &WsState,
    owner: u64,
    allowed: bool,
    control: &ControlMessage,
    event_tx: &mpsc::UnboundedSender<Message>,
) -> Result<String, (&'static str, String)> {
    // 权限判定（S2-3）：约定 "control" 权限包含监听能力；开放访问模式下
    // 与现有控制权限一致（任务书 S2-3：A-1 决策落地前）。
    if !allowed {
        return Err(("permission_required", "当前设备无监听权限".into()));
    }
    // 消息大小上限（S2-1）：SDP 为大消息的唯一来源。
    let payload = serde_json::to_string(&control.data).unwrap_or_default();
    if payload.len() > MAX_MONITOR_MESSAGE_BYTES {
        return Err(("payload_too_large", "监听信令消息超过大小上限".into()));
    }
    match control.action.as_str() {
        "monitor_start" => {
            let bus_id = control
                .data
                .get("bus_id")
                .and_then(|v| v.as_str())
                .ok_or(("invalid_request", "缺少 bus_id".into()))?;
            let peer_id = state
                .monitor
                .start_peer(owner, bus_id)
                .map_err(|e| (e.code(), e.to_string()))?;
            Ok(json!({
                "seq": control.seq,
                "ack": "monitor_start",
                "peer_id": peer_id,
            })
            .to_string())
        }
        "webrtc_offer" => {
            let peer_id = control
                .data
                .get("peer_id")
                .and_then(|v| v.as_u64())
                .ok_or(("invalid_request", "缺少 peer_id".into()))?;
            let sdp = control
                .data
                .get("sdp")
                .and_then(|v| v.as_str())
                .ok_or(("invalid_request", "缺少 sdp".into()))?
                .to_owned();
            // 服务端 trickle 候选经独立任务转成下行事件。
            let (cand_tx, mut cand_rx) = mpsc::unbounded_channel::<RTCIceCandidateInit>();
            let forward_tx = event_tx.clone();
            let forward_peer = peer_id;
            tokio::spawn(async move {
                while let Some(init) = cand_rx.recv().await {
                    let event = json!({
                        "event": "webrtc_ice_candidate",
                        "data": { "peer_id": forward_peer, "candidate": init },
                    });
                    if forward_tx
                        .send(Message::Text(event.to_string().into()))
                        .is_err()
                    {
                        break;
                    }
                }
            });
            let answer_sdp = state
                .monitor
                .offer_peer(owner, peer_id, sdp, cand_tx)
                .await
                .map_err(|e| (e.code(), e.to_string()))?;
            // 先回 ack，再推 webrtc_answer 事件（客户端按 event 处理）。
            let _ = event_tx.send(
                json!({
                    "event": "webrtc_answer",
                    "data": { "peer_id": peer_id, "sdp": answer_sdp },
                })
                .to_string()
                .into(),
            );
            Ok(json!({
                "seq": control.seq,
                "ack": "webrtc_offer",
            })
            .to_string())
        }
        "webrtc_ice_candidate" => {
            let peer_id = control
                .data
                .get("peer_id")
                .and_then(|v| v.as_u64())
                .ok_or(("invalid_request", "缺少 peer_id".into()))?;
            let candidate: RTCIceCandidateInit = control
                .data
                .get("candidate")
                .cloned()
                .map(serde_json::from_value)
                .transpose()
                .map_err(|e| ("invalid_request", format!("candidate 格式错误: {e}")))?
                .ok_or(("invalid_request", "缺少 candidate".into()))?;
            state
                .monitor
                .add_ice(owner, peer_id, candidate)
                .await
                .map_err(|e| (e.code(), e.to_string()))?;
            Ok(json!({
                "seq": control.seq,
                "ack": "webrtc_ice_candidate",
            })
            .to_string())
        }
        "monitor_stop" => {
            let peer_id = control
                .data
                .get("peer_id")
                .and_then(|v| v.as_u64())
                .ok_or(("invalid_request", "缺少 peer_id".into()))?;
            state
                .monitor
                .stop_peer(owner, peer_id)
                .await
                .map_err(|e| (e.code(), e.to_string()))?;
            Ok(json!({
                "seq": control.seq,
                "ack": "monitor_stop",
            })
            .to_string())
        }
        other => Err(("unknown_action", format!("未知监听 action: {other}"))),
    }
}

// ---------------------------------------------------------------------------
// 配对与可信设备（子任务 4）
// ---------------------------------------------------------------------------

/// 配对请求体：`secret` 或 `pin` 二选一（冻结文档 §2）。
#[derive(Deserialize)]
struct PairRequest {
    #[serde(default)]
    secret: Option<String>,
    #[serde(default)]
    pin: Option<String>,
    client_name: String,
}

/// `POST /api/auth/pair`：配对成功后签发持久化凭证（Set-Cookie）。
async fn pair_handler(
    State(state): State<WsState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(body): Json<PairRequest>,
) -> Response {
    let client_ip = addr.ip().to_string();
    match state.auth.pair(
        body.secret.as_deref(),
        body.pin.as_deref(),
        &body.client_name,
        &client_ip,
    ) {
        Ok(credential) => {
            let mut response = (
                StatusCode::OK,
                Json(json!({ "ok": true, "device_name": body.client_name })),
            )
                .into_response();
            response
                .headers_mut()
                .insert(header::SET_COOKIE, set_cookie(&credential, state.is_https));
            response
        }
        Err(error) => auth_error_response(&error),
    }
}

/// `GET /api/auth/session`：查询当前连接所属可信设备与权限。
async fn session_handler(State(state): State<WsState>, headers: HeaderMap) -> Response {
    let cookie = extract_cookie(&headers, COOKIE_NAME);
    match state.auth.verify_credential(cookie.as_deref()) {
        Some(device) => Json(json!({ "ok": true, "device": device })).into_response(),
        None => (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response(),
    }
}

/// `POST /api/auth/forget`：忘记当前设备（删除凭证并关闭其连接）。
async fn forget_handler(State(state): State<WsState>, headers: HeaderMap) -> Response {
    let cookie = extract_cookie(&headers, COOKIE_NAME);
    let Some(device) = state.auth.verify_credential(cookie.as_deref()) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response();
    };
    match state.auth.forget(&device.id) {
        Ok(()) => {
            let mut response = (StatusCode::OK, Json(json!({ "ok": true }))).into_response();
            // 同时清掉本机 Cookie。
            response.headers_mut().insert(
                header::SET_COOKIE,
                HeaderValue::from_str(&format!(
                    "{COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0"
                ))
                .expect("Set-Cookie 头应合法"),
            );
            response
        }
        Err(error) => auth_error_response(&error),
    }
}

fn auth_error_response(error: &AuthError) -> Response {
    let status = match error {
        AuthError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        AuthError::PairingClosed => StatusCode::FORBIDDEN,
        AuthError::InvalidCredential => StatusCode::UNAUTHORIZED,
        AuthError::Unauthorized => StatusCode::UNAUTHORIZED,
        AuthError::DeviceNotFound => StatusCode::NOT_FOUND,
        AuthError::Persist(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (
        status,
        Json(json!({ "error": "auth_failed", "message": error.to_string() })),
    )
        .into_response()
}

/// 构造持久化凭证 Cookie（HTTPS 模式附加 `Secure`；HTTP 模式浏览器会拒绝
/// `Secure` 属性，按 ADR-007 仅提供轻量配对）。
fn set_cookie(credential: &str, is_https: bool) -> HeaderValue {
    let secure = if is_https { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{COOKIE_NAME}={credential}; Path=/; HttpOnly; SameSite=Strict; Max-Age={COOKIE_MAX_AGE}{secure}"
    ))
    .expect("Set-Cookie 头应合法")
}

/// WebSocket Origin 校验：Origin 的 scheme、主机名（含 IPv6）与端口必须与请求 Host 一致。
///
/// 无 Origin 头（非浏览器客户端）放行；存在但非 UTF-8 或不匹配一律返回 false（上层 403）。
fn origin_matches_request(headers: &HeaderMap, is_https: bool) -> bool {
    let Some(raw_origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let Ok(origin) = raw_origin.to_str() else {
        return false;
    };
    let Ok(origin_uri) = origin.parse::<axum::http::Uri>() else {
        return false;
    };
    let expected_scheme = if is_https { "https" } else { "http" };
    if !origin_uri
        .scheme_str()
        .is_some_and(|s| s.eq_ignore_ascii_case(expected_scheme))
    {
        return false;
    }
    let Some(origin_host) = origin_uri.host() else {
        return false;
    };
    let default_port = if is_https { 443 } else { 80 };
    let origin_port = origin_uri.port_u16().unwrap_or(default_port);

    let Some(raw_host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let Ok(authority) = raw_host.parse::<axum::http::uri::Authority>() else {
        return false;
    };
    let host = authority.host();
    let port = authority.port_u16().unwrap_or(default_port);
    host.eq_ignore_ascii_case(origin_host) && port == origin_port
}

// ---------------------------------------------------------------------------
// 上行控制
// ---------------------------------------------------------------------------

/// 控制消息（协议 §1.3 + Phase 6.3 监听信令）。
#[derive(Deserialize)]
struct ControlMessage {
    seq: u64,
    action: String,
    #[serde(default)]
    data: serde_json::Value,
}

/// 同连接内按 `seq` 幂等：记录已响应内容，重复 seq 直接回旧响应。
#[derive(Default)]
struct SeqCache {
    responses: HashMap<u64, String>,
    order: VecDeque<u64>,
}

impl SeqCache {
    fn get(&self, seq: &u64) -> Option<&String> {
        self.responses.get(seq)
    }

    fn insert(&mut self, seq: u64, response: String) {
        if self.responses.contains_key(&seq) {
            return;
        }
        self.responses.insert(seq, response);
        self.order.push_back(seq);
        while self.order.len() > MAX_SEQ_CACHE {
            if let Some(oldest) = self.order.pop_front() {
                self.responses.remove(&oldest);
            }
        }
    }
}

/// 处理一条上行控制消息，返回要回复的 JSON 文本；非 JSON 消息返回错误响应。
fn handle_control(
    hub: &StateHub,
    allowed: bool,
    text: &str,
    cache: &mut SeqCache,
) -> Option<String> {
    let message: ControlMessage = match serde_json::from_str(text) {
        Ok(message) => message,
        Err(error) => {
            return Some(
                json!({
                    "error": "invalid_json",
                    "message": format!("消息解析失败: {error}")
                })
                .to_string(),
            );
        }
    };
    if let Some(cached) = cache.get(&message.seq) {
        return Some(cached.clone());
    }
    if !allowed {
        let response = json!({
            "seq": message.seq,
            "error": "rejected",
            "code": "permission_required",
            "message": "当前设备无控制权限"
        })
        .to_string();
        cache.insert(message.seq, response.clone());
        return Some(response);
    }

    let result = control_to_edit(&message)
        .and_then(|edit| hub.apply_route_edit(edit).map_err(|e| e.to_string()));
    let response = match result {
        Ok(()) => json!({ "seq": message.seq, "ack": message.action }),
        Err(error) => json!({ "seq": message.seq, "error": "rejected", "message": error }),
    };
    let response = response.to_string();
    cache.insert(message.seq, response.clone());
    Some(response)
}

/// 协议 action → `RouteEdit` 映射（冻结文档 §1.3；非法命令返回 Err，不改变状态）。
fn control_to_edit(message: &ControlMessage) -> Result<RouteEdit, String> {
    let data = &message.data;
    match message.action.as_str() {
        "set_send_gain" => Ok(RouteEdit::SetSendGain {
            send_id: SendId(get_str(data, "send_id")?),
            gain_db: get_f32(data, "gain_db")?,
        }),
        "set_send_muted" => Ok(RouteEdit::SetSendMuted {
            send_id: SendId(get_str(data, "send_id")?),
            muted: get_bool(data, "muted")?,
        }),
        "set_send_enabled" => Ok(RouteEdit::SetSendEnabled {
            send_id: SendId(get_str(data, "send_id")?),
            enabled: get_bool(data, "enabled")?,
        }),
        "add_send" => {
            // 协议适配层补齐初始参数后映射为 SourceToBus（冻结文档 §1.3）。
            Ok(RouteEdit::SetSend(SendSpec::SourceToBus {
                id: SendId(get_str(data, "send_id")?),
                source_id: SourceId(get_str(data, "source_id")?),
                bus_id: BusId(get_str(data, "output_channel_id")?),
                gain_db: 0.0,
                muted: false,
                enabled: true,
                channel_map: Vec::new(),
            }))
        }
        other => Err(format!("未知 action: {other}")),
    }
}

fn get_str(value: &serde_json::Value, key: &str) -> Result<String, String> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("缺少字段 {key}"))
}

fn get_f32(value: &serde_json::Value, key: &str) -> Result<f32, String> {
    value
        .get(key)
        .and_then(serde_json::Value::as_f64)
        .map(|v| v as f32)
        .ok_or_else(|| format!("缺少字段 {key}"))
}

fn get_bool(value: &serde_json::Value, key: &str) -> Result<bool, String> {
    value
        .get(key)
        .and_then(serde_json::Value::as_bool)
        .ok_or_else(|| format!("缺少字段 {key}"))
}

// ---------------------------------------------------------------------------
// 下行：initial_state 全量快照
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct PresetBriefDto {
    id: String,
    name: String,
}

#[derive(Serialize)]
struct InitialState {
    state_revision: u64,
    engine_status: String,
    sample_rate: u32,
    sources: Vec<SourceDto>,
    output_channels: Vec<OutputChannelDto>,
    external_outputs: Vec<ExternalOutputDto>,
    sends: Vec<SendDto>,
    /// 6.3：当前可监听的输出通道（bus）id 列表（S2-4，避免重复建模）。
    monitor_available: Vec<String>,
    /// 当前激活的场景预设 ID。
    active_preset_id: String,
    /// 可切换的场景预设清单。
    presets: Vec<PresetBriefDto>,
}

#[derive(Serialize)]
struct SourceDto {
    id: String,
    kind: String,
    display_name: String,
    endpoint_id: Option<String>,
    process_id: Option<u32>,
}

#[derive(Serialize)]
struct OutputChannelDto {
    id: String,
    display_name: String,
}

#[derive(Serialize)]
struct ExternalOutputDto {
    id: String,
    endpoint_id: String,
    display_name: String,
    kind: String,
}

#[derive(Serialize)]
struct SendDto {
    send_id: String,
    source: Option<String>,
    output_channel: Option<String>,
    external_output: Option<String>,
    gain_db: f32,
    muted: bool,
    enabled: bool,
    channel_map: Vec<[u16; 2]>,
}

fn source_kind_str(kind: &SourceKind) -> &'static str {
    match kind {
        SourceKind::DeviceCapture => "device_capture",
        SourceKind::DeviceLoopback => "device_loopback",
        SourceKind::ProcessLoopback => "process_loopback",
        SourceKind::Vban => "vban",
    }
}

fn sink_kind_str(kind: &SinkKind) -> &'static str {
    match kind {
        SinkKind::Device => "device",
        SinkKind::Vban => "vban",
    }
}

/// 构建全量快照（冻结文档 §1.2）。
fn build_initial_state(hub: &StateHub) -> InitialState {
    let graph = hub.route_snapshot();
    let engine = hub.engine();
    let status = engine.as_ref().map(|engine| engine.status());
    drop(engine);
    let mut monitor_available: Vec<String> = hub
        .monitor_taps()
        .into_iter()
        .map(|(bus, _)| bus.0)
        .collect();
    monitor_available.sort();
    let active_preset_id = hub.active_preset_id();
    let presets = hub
        .preset_summaries()
        .into_iter()
        .map(|p| PresetBriefDto {
            id: p.id,
            name: p.name,
        })
        .collect();

    InitialState {
        state_revision: hub.revision(),
        engine_status: status
            .as_ref()
            .map(|status| status.state.as_str().to_string())
            .unwrap_or_else(|| "stopped".to_owned()),
        sample_rate: INTERNAL_SAMPLE_RATE,
        monitor_available,
        active_preset_id,
        presets,
        sources: graph
            .sources
            .iter()
            .map(|source| SourceDto {
                id: source.id.0.clone(),
                kind: source_kind_str(&source.kind).to_owned(),
                display_name: source.display_name.clone(),
                endpoint_id: source.endpoint_id.as_ref().map(|id| id.0.clone()),
                process_id: source.process_id,
            })
            .collect(),
        output_channels: graph
            .buses
            .iter()
            .map(|bus| OutputChannelDto {
                id: bus.id.0.clone(),
                display_name: bus.display_name.clone(),
            })
            .collect(),
        external_outputs: graph
            .sinks
            .iter()
            .map(|sink| ExternalOutputDto {
                id: sink.id.0.clone(),
                endpoint_id: sink.endpoint_id.0.clone(),
                display_name: sink.display_name.clone(),
                kind: sink_kind_str(&sink.kind).to_owned(),
            })
            .collect(),
        sends: graph
            .sends
            .iter()
            .map(|send| {
                let (source, output_channel, external_output) = match send {
                    SendSpec::SourceToBus {
                        source_id, bus_id, ..
                    } => (Some(source_id.0.clone()), Some(bus_id.0.clone()), None),
                    SendSpec::BusToSink {
                        bus_id, sink_id, ..
                    } => (None, Some(bus_id.0.clone()), Some(sink_id.0.clone())),
                };
                SendDto {
                    send_id: send.id().0.clone(),
                    source,
                    output_channel,
                    external_output,
                    gain_db: send.gain_db(),
                    muted: send.muted(),
                    enabled: send.enabled(),
                    channel_map: send
                        .channel_map()
                        .iter()
                        .map(|(input, output)| [*input, *output])
                        .collect(),
                }
            })
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// 下行：二进制 meter 帧（方案 2 §4.2）
// ---------------------------------------------------------------------------

/// 幅度 → dBFS（下限 -120 dBFS）。
fn amp_to_dbfs(amp: f32) -> f32 {
    if amp <= 1e-9 {
        -120.0
    } else {
        (20.0 * amp.log10()).max(-120.0)
    }
}

fn timestamp_ms() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u32
}

/// 编码二进制 meter 帧：
/// `0x01 | N(u8) | ts(u32 LE) | (len(u8) + id + peak(f32 LE) + rms(f32 LE)) × N`
fn encode_meter_frame(nodes: &[(String, f32, f32)], timestamp_ms: u32) -> Vec<u8> {
    let count = nodes.len().min(255);
    let slice = &nodes[..count];
    let capacity = 6 + slice
        .iter()
        .map(|(id, _, _)| 1 + id.len().min(255) + 8)
        .sum::<usize>();
    let mut buf = Vec::with_capacity(capacity);
    buf.push(0x01);
    buf.push(count as u8);
    buf.extend_from_slice(&timestamp_ms.to_le_bytes());
    for (id, peak_db, rms_db) in slice {
        let id_bytes = id.as_bytes();
        let id_len = id_bytes.len().min(255);
        buf.push(id_len as u8);
        buf.extend_from_slice(&id_bytes[..id_len]);
        buf.extend_from_slice(&peak_db.to_le_bytes());
        buf.extend_from_slice(&rms_db.to_le_bytes());
    }
    buf
}

/// 从引擎统计构建一帧 meter 数据（按 send id 排序，保证帧内顺序稳定）。
fn build_meter_frame(hub: &StateHub) -> Vec<u8> {
    let engine = hub.engine();
    let stats = engine.as_ref().map(|engine| engine.status().stats);
    drop(engine);
    let stats = match stats {
        Some(stats) => stats,
        None => return encode_meter_frame(&[], timestamp_ms()),
    };
    let mut nodes: Vec<(String, f32, f32)> = stats
        .send_peaks
        .iter()
        .map(|(id, peaks)| {
            let rms = stats.send_rms.get(id).copied().unwrap_or([0.0f32; 2]);
            let peak_db = amp_to_dbfs(peaks[0].max(peaks[1]));
            let rms_db = amp_to_dbfs(rms[0].max(rms[1]));
            (id.clone(), peak_db, rms_db)
        })
        .collect();
    nodes.sort_by(|a, b| a.0.cmp(&b.0));
    encode_meter_frame(&nodes, timestamp_ms())
}

/// 启动 meter 广播任务（`meter_hz` 为原型对比频率，默认 30）。
/// 无订阅者时跳过引擎统计轮询；返回 `(tx, JoinHandle)` 供服务关闭时显式中止。
pub fn spawn_meter_task(
    hub: Arc<StateHub>,
    meter_hz: u16,
) -> (broadcast::Sender<Vec<u8>>, tokio::task::JoinHandle<()>) {
    let (tx, _) = broadcast::channel(64);
    let task_tx = tx.clone();
    let hz = meter_hz.max(1);
    let handle = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs_f64(1.0 / f64::from(hz)));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            if task_tx.receiver_count() == 0 {
                continue;
            }
            let frame = build_meter_frame(&hub);
            let _ = task_tx.send(frame);
        }
    });
    (tx, handle)
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_hub() -> Arc<StateHub> {
        Arc::new(StateHub::new(std::env::temp_dir().join(format!(
            "loopmaster-ws-{}-{:?}.json",
            std::process::id(),
            std::thread::current().id()
        ))))
    }

    /// 准备一张 source→bus→sink 的图。
    fn populate_graph(hub: &StateHub) {
        use loopmaster_audio_core::{BusSpec, EndpointId, SinkSpec, SourceSpec};
        hub.apply_route_edit(RouteEdit::AddSource(SourceSpec {
            id: SourceId("src_mic_1".into()),
            kind: SourceKind::DeviceCapture,
            endpoint_id: Some(EndpointId("endpoint-1".into())),
            process_id: None,
            executable_path: None,
            stream_name: None,
            device_name: None,
            display_name: "麦克风".into(),
        }))
        .unwrap();
        hub.apply_route_edit(RouteEdit::AddBus(BusSpec {
            id: BusId("bus_master_1".into()),
            display_name: "主通道".into(),
        }))
        .unwrap();
        hub.apply_route_edit(RouteEdit::AddSink(SinkSpec {
            id: loopmaster_audio_core::SinkId("out_spk_1".into()),
            endpoint_id: EndpointId("endpoint-out".into()),
            display_name: "扬声器".into(),
            kind: SinkKind::Device,
            stream_name: None,
            remote_addr: None,
            device_name: None,
        }))
        .unwrap();
        hub.apply_route_edit(RouteEdit::SetSend(SendSpec::SourceToBus {
            id: SendId("send_mic_to_master".into()),
            source_id: SourceId("src_mic_1".into()),
            bus_id: BusId("bus_master_1".into()),
            gain_db: -6.0,
            muted: false,
            enabled: true,
            channel_map: Vec::new(),
        }))
        .unwrap();
    }

    #[test]
    fn control_mapping_matches_frozen_protocol() {
        let gain = serde_json::from_str::<ControlMessage>(
            r#"{"seq":101,"action":"set_send_gain","data":{"send_id":"send_mic_to_master","gain_db":-6.0}}"#,
        )
        .unwrap();
        assert!(matches!(
            control_to_edit(&gain).unwrap(),
            RouteEdit::SetSendGain { .. }
        ));

        let add = serde_json::from_str::<ControlMessage>(
            r#"{"seq":103,"action":"add_send","data":{"send_id":"s1","source_id":"src_mic_1","output_channel_id":"bus_master_1"}}"#,
        )
        .unwrap();
        match control_to_edit(&add).unwrap() {
            RouteEdit::SetSend(SendSpec::SourceToBus {
                gain_db,
                muted,
                enabled,
                ref channel_map,
                ..
            }) => {
                assert_eq!(gain_db, 0.0);
                assert!(!muted);
                assert!(enabled);
                assert!(channel_map.is_empty());
            }
            other => panic!("add_send 应映射为 SetSend(SourceToBus)，得到 {other:?}"),
        }

        let unknown =
            serde_json::from_str::<ControlMessage>(r#"{"seq":1,"action":"bogus","data":{}}"#)
                .unwrap();
        assert!(control_to_edit(&unknown).is_err());
    }

    #[test]
    fn apply_control_ack_and_idempotent_seq() {
        let hub = temp_hub();
        populate_graph(&hub);
        let mut cache = SeqCache::default();
        let ack = handle_control(
            &hub,
            true,
            r#"{"seq":101,"action":"set_send_gain","data":{"send_id":"send_mic_to_master","gain_db":-3.0}}"#,
            &mut cache,
        )
        .expect("应返回响应");
        assert!(ack.contains(r#""ack":"set_send_gain""#), "{ack}");
        assert!(ack.contains(r#""seq":101"#), "{ack}");
        assert_eq!(
            hub.route_snapshot().sends[0].gain_db(),
            -3.0,
            "增益应写入权威状态"
        );

        // 重复 seq：幂等，返回同一响应且不重复应用。
        let again = handle_control(
            &hub,
            true,
            r#"{"seq":101,"action":"set_send_gain","data":{"send_id":"send_mic_to_master","gain_db":0.0}}"#,
            &mut cache,
        )
        .expect("应返回响应");
        assert_eq!(again, ack, "重复 seq 应返回缓存响应");
        assert_eq!(
            hub.route_snapshot().sends[0].gain_db(),
            -3.0,
            "重复 seq 不得改变状态"
        );
    }

    #[test]
    fn control_requires_permission() {
        let hub = temp_hub();
        populate_graph(&hub);
        let mut cache = SeqCache::default();
        let response = handle_control(
            &hub,
            false,
            r#"{"seq":11,"action":"set_send_gain","data":{"send_id":"send_mic_to_master","gain_db":0.0}}"#,
            &mut cache,
        )
        .expect("应返回拒绝响应");
        assert!(
            response.contains(r#""code":"permission_required""#),
            "{response}"
        );
        assert_eq!(
            hub.route_snapshot().sends[0].gain_db(),
            -6.0,
            "无权限不得修改状态"
        );
    }

    #[test]
    fn invalid_control_returns_error_without_mutation() {
        let hub = temp_hub();
        populate_graph(&hub);
        let mut cache = SeqCache::default();
        let response = handle_control(
            &hub,
            true,
            r#"{"seq":7,"action":"set_send_gain","data":{"send_id":"missing","gain_db":-3.0}}"#,
            &mut cache,
        )
        .expect("应返回响应");
        assert!(response.contains(r#""error":"rejected""#), "{response}");
        assert_eq!(hub.route_snapshot().sends[0].gain_db(), -6.0, "状态不变");
    }

    #[test]
    fn initial_state_projects_authoritative_snapshot() {
        let hub = temp_hub();
        populate_graph(&hub);
        let state = build_initial_state(&hub);
        assert_eq!(state.sources.len(), 1);
        assert_eq!(state.sources[0].kind, "device_capture");
        assert_eq!(state.output_channels.len(), 1);
        assert_eq!(state.external_outputs.len(), 1);
        let send = &state.sends[0];
        assert_eq!(send.send_id, "send_mic_to_master");
        assert_eq!(send.source.as_deref(), Some("src_mic_1"));
        assert_eq!(send.output_channel.as_deref(), Some("bus_master_1"));
        assert!(send.external_output.is_none());
        assert_eq!(send.gain_db, -6.0);
        assert_eq!(state.sample_rate, INTERNAL_SAMPLE_RATE);
        assert!(state.state_revision >= 4, "至少包含 4 次编辑");
    }

    #[test]
    fn meter_frame_encoding_matches_protocol() {
        let nodes = vec![
            ("send_mic_to_master".to_owned(), -6.0f32, -18.0f32),
            ("send_master_to_spk".to_owned(), -3.0f32, -12.0f32),
        ];
        let frame = encode_meter_frame(&nodes, 1234);
        assert_eq!(frame[0], 0x01);
        assert_eq!(frame[1], 2);
        assert_eq!(u32::from_le_bytes(frame[2..6].try_into().unwrap()), 1234);

        // 第一条节点
        let mut cursor = 6;
        let len0 = frame[cursor] as usize;
        cursor += 1;
        assert_eq!(&frame[cursor..cursor + len0], b"send_mic_to_master");
        cursor += len0;
        let peak0 = f32::from_le_bytes(frame[cursor..cursor + 4].try_into().unwrap());
        assert!((peak0 + 6.0).abs() < 1e-5);
        let rms0 = f32::from_le_bytes(frame[cursor + 4..cursor + 8].try_into().unwrap());
        assert!((rms0 + 18.0).abs() < 1e-5);
    }

    #[test]
    fn amp_to_dbfs_is_floor_and_log() {
        assert!((amp_to_dbfs(1.0) - 0.0).abs() < 1e-5);
        assert!((amp_to_dbfs(0.5) + 6.0206).abs() < 1e-3);
        assert_eq!(amp_to_dbfs(0.0), -120.0);
        assert_eq!(amp_to_dbfs(1e-12), -120.0);
    }

    #[test]
    fn seq_cache_evicts_oldest() {
        let mut cache = SeqCache::default();
        for seq in 0..MAX_SEQ_CACHE + 10 {
            cache.insert(seq as u64, format!("r{seq}"));
        }
        assert!(!cache.responses.contains_key(&0), "最旧 seq 应被淘汰");
        assert_eq!(cache.responses.len(), MAX_SEQ_CACHE);
        assert!(cache.responses.contains_key(&(MAX_SEQ_CACHE as u64 + 9)));
    }

    #[tokio::test]
    async fn switch_preset_control_checks_permission_and_idempotency() {
        let hub = Arc::new(temp_hub());
        let p2 = hub.create_preset("游戏模式".into(), false).unwrap();
        let state = build_initial_state(&hub);
        assert_eq!(state.presets.len(), 2);
        assert_eq!(state.active_preset_id, hub.active_preset_id());

        let mut cache = SeqCache::default();
        // 无权限拒绝
        let denied = handle_switch_preset_control(
            &hub,
            false,
            ControlMessage {
                seq: 1,
                action: "switch_preset".into(),
                data: json!({ "preset_id": p2.id }),
            },
            &mut cache,
        )
        .await;
        assert!(
            denied.contains(r#""code":"permission_required""#),
            "{denied}"
        );
        assert_ne!(hub.active_preset_id(), p2.id);

        // 允许后成功切换，重复 seq 幂等回放
        let ok = handle_switch_preset_control(
            &hub,
            true,
            ControlMessage {
                seq: 2,
                action: "switch_preset".into(),
                data: json!({ "preset_id": p2.id }),
            },
            &mut cache,
        )
        .await;
        assert!(ok.contains(r#""ack":"switch_preset""#), "{ok}");
        assert_eq!(hub.active_preset_id(), p2.id);

        let replay = handle_switch_preset_control(
            &hub,
            true,
            ControlMessage {
                seq: 2,
                action: "switch_preset".into(),
                data: json!({ "preset_id": "missing" }),
            },
            &mut cache,
        )
        .await;
        assert_eq!(replay, ok);
    }
}
