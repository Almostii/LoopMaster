//! 网络身份、mDNS 发现/发布、VBAN 桥接、内嵌 Web 控制台及配对/证书命令。

use std::sync::Arc;
use std::thread;

use loopmaster_app_service::{
    local_ipv4_addresses, AppConfig, CaTrustStatus, ConfigError, DeviceSummary, EngineCommand,
    NetworkBridge, NetworkDiscovery, NetworkEvent, NodeIdentity, NodeIdentityBrief, NodeMeta,
    PairingInfo, WebServerConfig, CAPS_VBAN_AUDIO, DEFAULT_METER_HZ, DEFAULT_WEB_PORT,
    VBAN_SERVICE_PORT,
};
use loopmaster_audio_core::{RouteGraph, SinkKind, SourceKind};
use loopmaster_audio_windows::AudioEngineState;
use tauri::Emitter;

use crate::background::log_line;
use crate::dto::{config_error_brief, NetworkNodeBrief, ServiceErrorBrief};
use crate::AppState;

/// 确保本机网络身份存在：读取配置中的 `network`，缺失 node_id 时生成并持久化。
pub(crate) fn ensure_node_identity(state: &AppState) -> NodeIdentityBrief {
    {
        let mut cached = state.identity();
        if !cached.node_id.is_empty() {
            // 网卡可能变化（切换 Wi-Fi/拔插网线），每次查询刷新本机 IP。
            cached.addresses = local_ipv4_addresses();
            return cached.clone();
        }
    }
    let mut config = match AppConfig::load_from(state.config_path()) {
        Ok(config) => config,
        Err(ConfigError::NotFound(_)) => AppConfig::new(RouteGraph::default()),
        Err(_) => return state.identity().clone(),
    };
    if config.network.node_id.is_none() {
        let identity = NodeIdentity::generate();
        config.network.node_id = Some(identity.node_id.clone());
        config.network.device_name = Some(identity.device_name);
        let _ = config.save_to(state.config_path());
    }
    let brief = NodeIdentityBrief {
        node_id: config.network.node_id.clone().unwrap_or_default(),
        device_name: config
            .network
            .device_name
            .clone()
            .unwrap_or_else(loopmaster_app_service::default_device_name),
        network_enabled: config.network.network_enabled,
        web_port: config.network.web_port,
        addresses: local_ipv4_addresses(),
    };
    state.store_identity(brief.clone());
    brief
}

/// 返回本机网络身份（node_id/device_name/network_enabled/web_port）。
#[tauri::command]
pub(crate) fn get_node_identity(state: tauri::State<'_, Arc<AppState>>) -> NodeIdentityBrief {
    ensure_node_identity(&state)
}

/// 返回当前局域网发现的 VBAN 节点列表快照。
#[tauri::command]
pub(crate) fn get_network_nodes(state: tauri::State<'_, Arc<AppState>>) -> Vec<NetworkNodeBrief> {
    let slot = state.discovery();
    match slot.as_ref() {
        Some(discovery) => discovery
            .snapshot()
            .iter()
            .map(NetworkNodeBrief::from_node)
            .collect(),
        None => Vec::new(),
    }
}

/// 手动添加一个 VBAN 网络节点（mDNS 不可用时的回退路径）。
#[tauri::command]
pub(crate) fn add_manual_vban_node(
    name: String,
    address: String,
    port: u16,
    stream_name: String,
    sample_rate: Option<u32>,
    channels: Option<u8>,
) -> Result<NetworkNodeBrief, ServiceErrorBrief> {
    let trimmed = address.trim();
    if trimmed.is_empty() {
        return Err(ServiceErrorBrief {
            category: "network",
            message: "IP 地址不能为空".into(),
            endpoint_id: None,
            hresult: None,
            hint: Some("请输入目标电脑的 IP 地址".into()),
        });
    }
    if trimmed.parse::<std::net::Ipv4Addr>().is_err() {
        return Err(ServiceErrorBrief {
            category: "network",
            message: format!("IP 地址格式无效：{trimmed}"),
            endpoint_id: None,
            hresult: None,
            hint: Some("请输入形如 192.168.1.50 的 IPv4 地址".into()),
        });
    }
    if port == 0 {
        return Err(ServiceErrorBrief {
            category: "network",
            message: "端口不能为 0".into(),
            endpoint_id: None,
            hresult: None,
            hint: Some(format!("默认 VBAN 端口为 {VBAN_SERVICE_PORT}")),
        });
    }
    let stream = if stream_name.trim().is_empty() {
        name.trim().to_owned()
    } else {
        stream_name.trim().to_owned()
    };
    if stream.is_empty() || stream.len() > 16 {
        return Err(ServiceErrorBrief {
            category: "network",
            message: "流名须为 1..16 个字符".into(),
            endpoint_id: None,
            hresult: None,
            hint: Some("可留空以使用显示名作为流名".into()),
        });
    }
    Ok(NetworkNodeBrief {
        node_id: format!("manual:{trimmed}:{port}:{stream}"),
        name: name.trim().to_owned(),
        addresses: vec![trimmed.to_owned()],
        port,
        sample_rate: sample_rate.unwrap_or(loopmaster_audio_core::INTERNAL_SAMPLE_RATE),
        channels: channels.unwrap_or(loopmaster_audio_core::INTERNAL_CHANNELS as u8),
        caps: CAPS_VBAN_AUDIO.to_owned(),
    })
}

/// 开启/关闭网络功能，并持久化到配置。
#[tauri::command]
pub(crate) fn set_network_enabled(
    enabled: bool,
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<NodeIdentityBrief, ServiceErrorBrief> {
    log_line(&format!("set_network_enabled: 进入 enabled={enabled}"));
    if !enabled {
        log_line("set_network_enabled: 步骤1 停止 mDNS 服务（后台线程）");
        stop_advertising(&state);
        log_line("set_network_enabled: 步骤2 停止 VBAN 桥接");
        stop_network_bridge(&state);
        log_line("set_network_enabled: 步骤3 停止内嵌 Web 控制台");
        stop_web_console(&state);
    } else {
        log_line("set_network_enabled: 步骤1 发布 mDNS 服务");
        start_advertising(app.clone(), &state)?;
        log_line("set_network_enabled: 步骤2 mDNS 服务已发布");
    }

    log_line("set_network_enabled: 步骤4 读取配置准备持久化");
    let mut config = match AppConfig::load_from(state.config_path()) {
        Ok(config) => config,
        Err(ConfigError::NotFound(_)) => AppConfig::new(RouteGraph::default()),
        Err(e) => {
            log_line(&format!("set_network_enabled: 配置读取失败 {e}"));
            if enabled {
                stop_advertising(&state);
            }
            return Err(config_error_brief(e));
        }
    };
    config.network.network_enabled = enabled;
    if let Err(e) = config.save_to(state.config_path()) {
        log_line(&format!("set_network_enabled: 配置保存失败 {e}"));
        if enabled {
            stop_advertising(&state);
        }
        return Err(config_error_brief(e));
    }
    log_line("set_network_enabled: 步骤5 配置已持久化");

    log_line("set_network_enabled: 步骤6 更新身份缓存");
    let (cached_node_id, cached_device_name, cached_web_port) = {
        let cached = state.identity();
        (
            cached.node_id.clone(),
            cached.device_name.clone(),
            cached.web_port,
        )
    };
    let mut brief = NodeIdentityBrief {
        node_id: cached_node_id,
        device_name: cached_device_name,
        network_enabled: enabled,
        web_port: cached_web_port,
        addresses: local_ipv4_addresses(),
    };
    state.store_identity(brief.clone());

    if enabled {
        if let Err(error) = start_web_console(&state) {
            log_line(&format!(
                "set_network_enabled: Web 控制台启动失败: {error:?}"
            ));
        } else {
            brief.web_port = state.identity().web_port;
        }
    }

    if enabled {
        log_line("set_network_enabled: 步骤7 检查引擎是否需重启以重建桥接");
        let running = {
            let engine = state.engine();
            engine
                .as_ref()
                .map(|e| e.status().state == AudioEngineState::Running)
                .unwrap_or(false)
        };
        if running {
            log_line("set_network_enabled: 步骤8 引擎运行中，重启以重建 VBAN 桥接");
            let bridge_state = state.inner().clone();
            std::thread::Builder::new()
                .name("loopmaster-restart-for-bridge".into())
                .spawn(move || {
                    let _op = bridge_state.route_operation();
                    if !bridge_state.identity().network_enabled {
                        return;
                    }
                    log_line("set_network_enabled: 后台重启引擎（stop）");
                    {
                        let engine = bridge_state.engine();
                        if let Some(e) = engine.as_ref() {
                            if let Err(err) = e.command(EngineCommand::Stop) {
                                log_line(&format!("set_network_enabled: 后台停止引擎失败: {err}"));
                            }
                        }
                    }
                    bridge_state.bump();
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    if !bridge_state.identity().network_enabled {
                        return;
                    }
                    log_line("set_network_enabled: 后台重启引擎（start）");
                    let start_ok = {
                        let engine = bridge_state.engine();
                        match engine.as_ref() {
                            Some(e) => match e.command(EngineCommand::Start) {
                                Ok(()) => true,
                                Err(err) => {
                                    log_line(&format!(
                                        "set_network_enabled: 后台重启引擎失败: {err}"
                                    ));
                                    false
                                }
                            },
                            None => false,
                        }
                    };
                    bridge_state.bump();
                    let should_spawn = start_ok && bridge_state.identity().network_enabled;
                    drop(_op);
                    if should_spawn {
                        log_line("set_network_enabled: 后台重启完成，spawn bridge");
                        spawn_network_bridge(app, bridge_state);
                    }
                })
                .expect("创建引擎重启线程失败");
        }
    }
    log_line("set_network_enabled: 完成（命令返回）");
    Ok(brief)
}

/// 启动局域网节点监听（Browser），并把节点上线/下线事件转发为 Tauri event。
pub(crate) fn start_browser(app: tauri::AppHandle, state: &AppState) {
    if state.discovery().is_some() {
        return;
    }
    let mut discovery = match NetworkDiscovery::new() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("启动局域网监听失败: {e}");
            return;
        }
    };
    let events = discovery.subscribe();
    if let Err(e) = discovery.start() {
        eprintln!("启动局域网监听失败: {e}");
        return;
    }
    let handle = app.clone();
    thread::Builder::new()
        .name("loopmaster-mdns-events".into())
        .spawn(move || {
            for event in events {
                match event {
                    NetworkEvent::NodeResolved(node) => {
                        let _ = handle.emit(
                            "node-resolved",
                            serde_json::json!({
                                "node": NetworkNodeBrief::from_node(&node),
                            }),
                        );
                    }
                    NetworkEvent::NodeRemoved(node_id) => {
                        let _ =
                            handle.emit("node-removed", serde_json::json!({ "node_id": node_id }));
                    }
                }
            }
        })
        .expect("创建 mDNS 事件转发线程失败");
    state.set_discovery(Some(discovery));
}

/// 发布本机 VBAN 服务（开启网络功能）。Browser 未启动时先启动它。
pub(crate) fn start_advertising(
    app: tauri::AppHandle,
    state: &AppState,
) -> Result<(), ServiceErrorBrief> {
    if state.discovery().is_none() {
        start_browser(app, state);
    }
    let identity = ensure_node_identity(state);
    if identity.node_id.is_empty() {
        return Err(ServiceErrorBrief {
            category: "network",
            message: "本机节点 ID 无效，无法发布服务".into(),
            endpoint_id: None,
            hresult: None,
            hint: Some("请检查配置文件后重试".into()),
        });
    }
    let meta = NodeMeta {
        node_id: identity.node_id.clone(),
        name: identity.device_name.clone(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        web_port: identity.web_port,
        sample_rate: loopmaster_audio_core::INTERNAL_SAMPLE_RATE,
        channels: loopmaster_audio_core::INTERNAL_CHANNELS as u8,
        caps: CAPS_VBAN_AUDIO.to_string(),
    };
    let node_identity = NodeIdentity {
        node_id: identity.node_id,
        device_name: identity.device_name,
    };
    let mut slot = state.discovery();
    let discovery = match slot.as_mut() {
        Some(d) => d,
        None => {
            return Err(ServiceErrorBrief {
                category: "network",
                message: "局域网监听未启动".into(),
                endpoint_id: None,
                hresult: None,
                hint: Some("请先开启网络功能".into()),
            });
        }
    };
    discovery
        .start_advertiser(&node_identity, &meta)
        .map_err(|e| ServiceErrorBrief {
            category: "network",
            message: format!("发布本机服务失败: {e}"),
            endpoint_id: None,
            hresult: None,
            hint: Some("请检查网络连接与端口占用后重试".into()),
        })?;
    drop(slot);
    state.bump();
    Ok(())
}

/// 下架本机 VBAN 服务（后台线程释放 mDNS daemon，不阻塞 UI）。
pub(crate) fn stop_advertising(state: &AppState) {
    let advertiser = {
        let mut slot = state.discovery();
        match slot.as_mut() {
            Some(discovery) => discovery.take_advertiser(),
            None => None,
        }
    };
    if let Some(advertiser) = advertiser {
        state.bump();
        log_line("stop_advertising: 后台线程关闭 mDNS 服务");
        std::thread::Builder::new()
            .name("loopmaster-mdns-shutdown".into())
            .spawn(move || {
                drop(advertiser);
                log_line("stop_advertising: mDNS 服务已关闭");
            })
            .expect("创建 mDNS 关闭线程失败");
    }
}

/// 停止 VBAN 网络桥接（幂等）。
pub(crate) fn stop_network_bridge(state: &AppState) {
    if let Some(bridge) = state.take_bridge_recovering() {
        drop(bridge);
    }
}

/// 启动内嵌 Web 控制台（幂等）。
pub(crate) fn start_web_console(state: &Arc<AppState>) -> Result<(), ServiceErrorBrief> {
    if state.web().is_some() {
        return Ok(());
    }
    let mut port = state.identity().web_port;
    if port == 0 {
        port = DEFAULT_WEB_PORT;
        let mut config = match AppConfig::load_from(state.config_path()) {
            Ok(config) => config,
            Err(ConfigError::NotFound(_)) => AppConfig::new(RouteGraph::default()),
            Err(e) => return Err(config_error_brief(e)),
        };
        config.network.web_port = port;
        config
            .save_to(state.config_path())
            .map_err(config_error_brief)?;
        let identity = {
            let mut identity = state.identity();
            identity.web_port = port;
            identity.clone()
        };
        state.store_identity(identity);
        log_line(&format!("web-server: web_port 缺省，已持久化端口 {port}"));
    }
    let server_config = WebServerConfig {
        port,
        tls: false,
        meter_hz: DEFAULT_METER_HZ,
    };
    match loopmaster_app_service::web_server::start(server_config, state.clone()) {
        Ok(handle) => {
            log_line(&format!("web-server: 已启动（http://<本机IP>:{port}）"));
            state.set_web(Some(handle));
            Ok(())
        }
        Err(error) => Err(ServiceErrorBrief {
            category: "network",
            message: format!("Web 控制台启动失败: {error}"),
            endpoint_id: None,
            hresult: None,
            hint: Some("请检查端口占用与配置目录权限后重试".into()),
        }),
    }
}

/// 停止内嵌 Web 控制台（幂等；优雅关闭放后台线程，不阻塞 UI）。
pub(crate) fn stop_web_console(state: &AppState) {
    let handle = state.web().take();
    if let Some(handle) = handle {
        state.bump();
        log_line("web-server: 后台线程优雅关闭");
        thread::Builder::new()
            .name("loopmaster-web-shutdown".into())
            .spawn(move || handle.shutdown())
            .expect("创建 Web 控制台关闭线程失败");
    }
}

/// 列出路由图中的 VBAN 源/目标摘要（用于诊断日志与存在性判断）。
fn describe_vban_nodes(graph: &RouteGraph) -> Vec<String> {
    let mut names = Vec::new();
    for s in &graph.sources {
        if s.kind == SourceKind::Vban {
            names.push(format!("source:{}", s.display_name));
        }
    }
    for s in &graph.sinks {
        if s.kind == SinkKind::Vban {
            names.push(format!(
                "sink:{} remote={:?} stream={:?}",
                s.display_name, s.remote_addr, s.stream_name
            ));
        }
    }
    names
}

fn graph_has_vban(graph: &RouteGraph) -> bool {
    graph.sources.iter().any(|s| s.kind == SourceKind::Vban)
        || graph.sinks.iter().any(|s| s.kind == SinkKind::Vban)
}

/// 异步建立 VBAN 网络桥接：短持锁轮询引擎网络句柄直至就绪并绑定 UDP 6980。
pub(crate) fn spawn_network_bridge(app: tauri::AppHandle, state: Arc<AppState>) {
    let network_enabled = {
        let cached = state.identity();
        if !cached.node_id.is_empty() {
            cached.network_enabled
        } else {
            drop(cached);
            AppConfig::load_from(state.config_path())
                .map(|c| c.network.network_enabled)
                .unwrap_or(false)
        }
    };
    if !network_enabled {
        log_line("spawn_network_bridge: 网络功能已关闭，不启动桥接（不收发 VBAN）");
        return;
    }

    let draft_vban = {
        let editor = state.editor();
        describe_vban_nodes(editor.draft())
    };
    let (config_vban, config_has_vban) = match AppConfig::load_from(state.config_path()) {
        Ok(config) => {
            let nodes = describe_vban_nodes(&config.graph);
            let has = !nodes.is_empty();
            (nodes, has)
        }
        Err(e) => (vec![format!("配置读取失败: {e}")], false),
    };
    log_line(&format!(
        "spawn_network_bridge: 草稿 VBAN 节点={:?} 配置 VBAN 节点={:?}",
        draft_vban, config_vban
    ));

    if draft_vban.is_empty() && !config_has_vban {
        log_line("spawn_network_bridge: 无 VBAN 节点，不启动桥接");
        return;
    }
    log_line("spawn_network_bridge: 检测到 VBAN 节点，启动桥接等待线程");
    let handle = app.clone();
    std::thread::Builder::new()
        .name("loopmaster-bridge-wait".into())
        .spawn(move || {
            log_line("bridge-wait: 轮询等待 supervisor 发送网络句柄...");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let mut handles = None;
            while std::time::Instant::now() < deadline {
                let (polled, still_active) = {
                    let engine = state.engine();
                    match engine.as_ref() {
                        Some(e) => {
                            let h = e.poll_network_handles();
                            let active = !matches!(
                                e.status().state,
                                AudioEngineState::Stopped | AudioEngineState::Failed
                            );
                            (h, active)
                        }
                        None => (None, false),
                    }
                };
                if let Some(h) = polled {
                    handles = Some(h);
                    break;
                }
                if !still_active {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            let Some(handles) = handles else {
                log_line("bridge-wait: 退出 - 引擎已停止或超时未收到网络句柄");
                return;
            };
            log_line(&format!(
                "bridge-wait: 拿到网络句柄 sources={} sinks={}",
                handles.vban_source_producers.len(),
                handles.vban_sink_consumers.len()
            ));
            let graph = {
                let draft = state.route_snapshot();
                if graph_has_vban(&draft) {
                    log_line("bridge-wait: 使用编辑器草稿作为桥接路由图");
                    draft
                } else {
                    match AppConfig::load_from(state.config_path()) {
                        Ok(config) => {
                            log_line("bridge-wait: 草稿无 VBAN，回退使用配置路由图");
                            config.graph
                        }
                        Err(_) => {
                            log_line("bridge-wait: 配置读取失败，仍用草稿");
                            draft
                        }
                    }
                }
            };
            let receiver_bind = format!("0.0.0.0:{}", VBAN_SERVICE_PORT)
                .parse()
                .expect("VBAN 端口常量合法");
            log_line(&format!("bridge-wait: 准备绑定 {receiver_bind} 并启动桥接"));
            match NetworkBridge::from_handles(receiver_bind, &graph, handles) {
                Ok(bridge) => {
                    state.set_bridge(Some(bridge));
                    log_line("bridge-wait: 成功 - 网络桥接已启动，6980 应处于监听");
                    let _ = handle.emit("network-bridge-ready", serde_json::json!({}));
                }
                Err(e) => {
                    log_line(&format!("bridge-wait: 失败 - 启动网络桥接失败: {e}"));
                }
            }
        })
        .expect("创建网络桥接等待线程失败");
}

// ---------------------------------------------------------------------------
// 本地 CA 信任与配对命令
// ---------------------------------------------------------------------------

#[tauri::command]
pub(crate) fn get_local_ca_status(state: tauri::State<'_, Arc<AppState>>) -> CaTrustStatus {
    match loopmaster_app_service::web_server::tls_dir_for(state.config_path()) {
        Some(dir) => loopmaster_app_service::local_ca_status(&dir),
        None => CaTrustStatus {
            installed: false,
            checked: false,
            ca_path: None,
            message: "配置目录无效，无法定位根证书。".to_owned(),
        },
    }
}

#[tauri::command]
pub(crate) fn install_local_ca(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<CaTrustStatus, String> {
    let dir = loopmaster_app_service::web_server::tls_dir_for(state.config_path())
        .ok_or_else(|| "配置目录无效，无法定位根证书。".to_owned())?;
    loopmaster_app_service::web_server::tls::install_local_ca(&dir).map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn remove_local_ca(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<CaTrustStatus, String> {
    let dir = loopmaster_app_service::web_server::tls_dir_for(state.config_path())
        .ok_or_else(|| "配置目录无效，无法定位根证书。".to_owned())?;
    loopmaster_app_service::web_server::tls::remove_local_ca(&dir).map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn start_pairing(state: tauri::State<'_, Arc<AppState>>) -> PairingInfo {
    state.auth().start_pairing()
}

#[tauri::command]
pub(crate) fn stop_pairing(state: tauri::State<'_, Arc<AppState>>) {
    state.auth().stop_pairing();
}

#[tauri::command]
pub(crate) fn get_pairing_status(state: tauri::State<'_, Arc<AppState>>) -> Option<PairingInfo> {
    state.auth().pairing_status()
}

#[tauri::command]
pub(crate) fn list_trusted_devices(state: tauri::State<'_, Arc<AppState>>) -> Vec<DeviceSummary> {
    state.auth().list_devices()
}

#[tauri::command]
pub(crate) fn forget_device(
    state: tauri::State<'_, Arc<AppState>>,
    device_id: String,
) -> Result<(), String> {
    state
        .auth()
        .forget(&device_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn reset_trust(state: tauri::State<'_, Arc<AppState>>) -> Result<(), String> {
    state.auth().reset().map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn get_pairing_required(state: tauri::State<'_, Arc<AppState>>) -> bool {
    state.require_pairing()
}

#[tauri::command]
pub(crate) fn set_pairing_required(
    state: tauri::State<'_, Arc<AppState>>,
    enabled: bool,
) -> Result<(), String> {
    state
        .set_require_pairing(enabled)
        .map_err(|error| error.to_string())
}
