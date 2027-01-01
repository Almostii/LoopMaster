//! LoopMaster 前端 Tauri 壳层 — command/event 适配层。
//!
//! 这是前端与 Rust 应用服务（app-service）之间的唯一命令/事件边界。React
//! 只维护展示模型和用户意图；WASAPI 枚举、引擎控制都在 Tauri command 执行
//! 的后台线程完成，不阻塞 UI 主线程，也不把实时音频结构暴露给前端。
//!
//! 子模块划分：
//! - `dto`：前端 DTO、事件序列化与路由编辑映射；
//! - `firewall`：Windows 防火墙检测与提权放行；
//! - `network`：节点身份、mDNS、VBAN 桥接、内嵌 Web 控制台、配对与本地 CA；
//! - `background`：进程自动重绑、监听抽头 pump、revision 转发与退出资源释放；
//! - `tray`：系统托盘图标与菜单；
//! - `window_style`：Windows 11 原生圆角、阴影与主题色 DWM 边框。

mod background;
mod dto;
mod firewall;
mod network;
mod tray;
mod window_style;

use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use tauri::{Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;

use loopmaster_app_service::{
    normalize_language, rebind_graph_endpoints, AppConfig, AppSettings, ConfigError,
    DeviceCompatibility, DeviceFlow, DeviceModel, DeviceRepository, DeviceStatus, DspNodeTarget,
    DspProbeTarget, DspTelemetrySnapshot, EngineCommand, EngineService, PresetSummary,
    ProcessRepository, RebindReport, ReboundNodeKind, RouteEdit, RouteEditor, ServiceError,
    ServiceEvent, StateHub,
};
use loopmaster_audio_core::{
    EndpointId, RouteGraph, RouteGraphError, SendId, SendSpec, SinkId, SinkKind, SourceId,
    SourceKind,
};
use loopmaster_audio_windows::{AudioEngineState, AudioEngineStats, AudioEngineStatus};

use crate::background::{
    log_line, shutdown_app_resources, spawn_monitor_tap_pump, spawn_process_watcher,
    spawn_revision_forwarder,
};
use crate::dto::{
    config_error_brief, request_to_route_edit, serialize_state, serialize_stats,
    service_error_brief, DeviceBrief, EngineStateBrief, EngineStatsBrief, LatestRelease,
    ProcessBrief, RouteEditRequest, RouteProfileSnapshot, ServiceErrorBrief,
};
use crate::network::{
    ensure_node_identity, spawn_network_bridge, start_advertising, start_browser,
    start_web_console, stop_network_bridge,
};

/// 壳层托管状态类型别名：权威状态全部持有在 `app-service::StateHub`。
pub(crate) type AppState = StateHub;

/// 解析配置文件路径：`<app_config_dir>/config.json`。
fn resolve_config_path(app: &tauri::AppHandle) -> PathBuf {
    let dir: std::path::PathBuf = app
        .path()
        .app_config_dir()
        .ok()
        .filter(|p: &std::path::PathBuf| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("创建配置目录失败，回退到当前目录: {e}");
        return std::path::PathBuf::from("config.json");
    }
    dir.join("config.json")
}

/// 首次启动引擎时创建服务，并派生事件转发线程；重复调用返回 `false`。
fn ensure_engine(app: &tauri::AppHandle, state: &AppState) -> Result<bool, ServiceError> {
    let mut engine_slot = state.engine();
    if engine_slot.is_some() {
        return Ok(false);
    }
    let draft = state.editor().draft().clone();
    let service = EngineService::new(draft)?;

    let receiver = service.subscribe();
    let handle = app.clone();
    thread::Builder::new()
        .name("loopmaster-tauri-events".into())
        .spawn(move || {
            for event in receiver {
                forward_event(&handle, event);
            }
        })
        .expect("创建事件转发线程失败");
    *engine_slot = Some(service);
    drop(engine_slot);
    state.bump();
    Ok(true)
}

fn validate_graph_endpoints_with_devices(
    graph: &RouteGraph,
    devices: &[DeviceModel],
) -> Result<(), ServiceErrorBrief> {
    for source in &graph.sources {
        let expected = match source.kind {
            SourceKind::DeviceCapture => Some(DeviceFlow::Capture),
            SourceKind::DeviceLoopback => Some(DeviceFlow::Render),
            SourceKind::ProcessLoopback | SourceKind::Vban => None,
        };
        if let Some(expected) = expected {
            let endpoint = source.endpoint_id.as_ref().ok_or_else(|| {
                ServiceErrorBrief::invalid_endpoint(
                    None,
                    format!("音源“{}”缺少 endpoint ID", source.display_name),
                )
            })?;
            validate_endpoint(devices, endpoint, expected, &source.display_name)?;
        }
    }
    for sink in &graph.sinks {
        if sink.kind == SinkKind::Vban {
            continue;
        }
        validate_endpoint(
            devices,
            &sink.endpoint_id,
            DeviceFlow::Render,
            &sink.display_name,
        )?;
    }
    Ok(())
}

fn emit_rebound_event(app: &tauri::AppHandle, report: &RebindReport) {
    if report.rebound.is_empty() {
        return;
    }
    let items: Vec<serde_json::Value> = report
        .rebound
        .iter()
        .map(|item| {
            log_line(&format!(
                "endpoint-rebind: 已自动重绑 {:?} '{}' ({} -> {}, 设备名: '{}')",
                item.node_kind,
                item.node_id,
                item.old_endpoint_id.0,
                item.new_endpoint_id.0,
                item.new_device_name
            ));
            serde_json::json!({
                "node_kind": match item.node_kind {
                    ReboundNodeKind::Source => "source",
                    ReboundNodeKind::Sink => "external",
                },
                "node_id": item.node_id,
                "display_name": item.display_name,
                "old_endpoint_id": item.old_endpoint_id.0,
                "new_endpoint_id": item.new_endpoint_id.0,
                "new_device_name": item.new_device_name,
            })
        })
        .collect();
    let _ = app.emit("devices-rebound", serde_json::json!({ "items": items }));
}

fn validate_endpoint<'a>(
    devices: &'a [DeviceModel],
    endpoint: &EndpointId,
    expected: DeviceFlow,
    display_name: &str,
) -> Result<&'a DeviceModel, ServiceErrorBrief> {
    let device = devices
        .iter()
        .find(|device| device.id == *endpoint)
        .ok_or_else(|| {
            ServiceErrorBrief::invalid_endpoint(
                Some(endpoint.0.clone()),
                format!("设备“{display_name}”当前不可用"),
            )
        })?;
    if device.flow != expected {
        return Err(ServiceErrorBrief::invalid_endpoint(
            Some(endpoint.0.clone()),
            format!(
                "设备“{display_name}”流向错误：需要 {} endpoint，实际为 {} endpoint",
                expected.as_str(),
                device.flow.as_str()
            ),
        ));
    }
    let compatible = matches!(
        (&device.compatibility, expected),
        (DeviceCompatibility::CaptureReady, DeviceFlow::Capture)
            | (DeviceCompatibility::RenderReady, DeviceFlow::Render)
    );
    if !compatible || device.status != DeviceStatus::Active {
        return Err(ServiceErrorBrief::invalid_endpoint(
            Some(endpoint.0.clone()),
            format!("设备“{display_name}”与当前音频格式不兼容"),
        ));
    }
    Ok(device)
}

fn reconcile_local_output_mute(state: &AppState, engine_running: bool) {
    if let Err(err) = state.sync_local_output_mute(engine_running) {
        log_line(&format!(
            "local-mute: 同步本机默认播放设备静音状态失败 (running={engine_running}): {err}"
        ));
    }
}

fn forward_event(app: &tauri::AppHandle, event: ServiceEvent) {
    if let ServiceEvent::StateChanged(s) = &event {
        if matches!(s, AudioEngineState::Stopped | AudioEngineState::Failed) {
            if let Some(state) = app.try_state::<Arc<AppState>>() {
                if !current_engine_running(&state) {
                    let _ = state.restore_local_output_mute();
                }
            }
        }
    }
    let (name, payload) = match event {
        ServiceEvent::StateChanged(s) => ("engine-state-changed", serialize_state(s)),
        ServiceEvent::StatsChanged(stats) => ("engine-stats-changed", serialize_stats(stats)),
        ServiceEvent::DeviceLost(id) => ("device-lost", serde_json::json!({ "endpoint_id": id.0 })),
        ServiceEvent::DeviceRestored(id) => (
            "device-restored",
            serde_json::json!({ "endpoint_id": id.0 }),
        ),
    };
    let _ = app.emit(name, payload);
}

// ---------------------------------------------------------------------------
// 只读与更新检查命令
// ---------------------------------------------------------------------------

/// 返回当前应用版本号（来自 Cargo.toml，与 tauri.conf.json 保持一致）。
#[tauri::command]
fn get_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// 从 GitHub Releases 跳转 URL 提取版本标签（剥离 `?query`、`#fragment` 与末尾 `/`）。
fn parse_latest_release_tag(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("/releases/tag/")?;
    let trimmed = rest
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('/');
    if trimmed.is_empty() || trimmed.contains('/') {
        return None;
    }
    Some(trimmed.to_owned())
}

/// 通过 Releases 页 302 跳转探测最新版本（放进 `spawn_blocking` 并设置超时）。
#[tauri::command]
async fn check_latest_release() -> Result<LatestRelease, String> {
    tauri::async_runtime::spawn_blocking(|| {
        const RELEASES_LATEST: &str = "https://github.com/Almostii/LoopMaster/releases/latest";
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(10))
            .build();
        let res = agent.get(RELEASES_LATEST).call().map_err(|e| match e {
            ureq::Error::Status(code, _) => {
                if code == 403 || code == 429 {
                    format!("GitHub 响应 {code}（限流或被拒），请稍后重试")
                } else {
                    format!("GitHub 响应 {code}")
                }
            }
            other => format!("网络错误：{other}"),
        })?;
        let url = res.get_url().to_string();
        let latest = parse_latest_release_tag(&url)
            .ok_or_else(|| format!("无法从跳转地址解析版本：{url}"))?;
        Ok(LatestRelease { latest, page: url })
    })
    .await
    .map_err(|e| format!("检查更新任务异常：{e}"))?
}

/// 枚举设备（后台执行，不阻塞 UI）。
#[tauri::command]
fn list_devices() -> Result<Vec<DeviceBrief>, ServiceErrorBrief> {
    let repository = DeviceRepository::new().map_err(service_error_brief)?;
    let devices = repository.list_devices().map_err(service_error_brief)?;
    Ok(devices.iter().map(DeviceBrief::from_model).collect())
}

/// 枚举当前存在音频会话的进程（Process Loopback 来源）。
#[tauri::command]
fn list_audio_processes() -> Result<Vec<ProcessBrief>, ServiceErrorBrief> {
    let repository = ProcessRepository::new().map_err(service_error_brief)?;
    let processes = repository
        .list_audio_processes()
        .map_err(service_error_brief)?;
    Ok(processes.iter().map(ProcessBrief::from_model).collect())
}

/// 返回进程可执行文件图标的 PNG data URI；无图标或平台不支持时返回 `None`。
#[tauri::command]
fn process_icon_data_uri(executable_path: String) -> Option<String> {
    loopmaster_audio_windows::process_icon_data_uri(&executable_path)
}

/// 当前 Route Profile 视图模型（只读快照）。
#[tauri::command]
fn get_route_snapshot(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<RouteProfileSnapshot, String> {
    let editor = state.editor();
    Ok(RouteProfileSnapshot::from_graph(editor.draft()))
}

/// 引擎尚未创建时的默认 Stopped 状态。
fn stopped_status() -> AudioEngineStatus {
    AudioEngineStatus {
        state: AudioEngineState::Stopped,
        running: false,
        failed: false,
        last_error: None,
        stats: AudioEngineStats::default(),
    }
}

/// 当前引擎状态（只读快照）。引擎尚未创建时返回 Stopped。
#[tauri::command]
fn get_engine_state(state: tauri::State<'_, Arc<AppState>>) -> EngineStateBrief {
    let status = match &*state.engine() {
        Some(engine) => engine.status(),
        None => stopped_status(),
    };
    EngineStateBrief::from_status(status)
}

/// 当前引擎统计（只读快照）。
#[tauri::command]
fn get_engine_stats(state: tauri::State<'_, Arc<AppState>>) -> EngineStatsBrief {
    let status = match &*state.engine() {
        Some(engine) => engine.status(),
        None => stopped_status(),
    };
    EngineStatsBrief::from_status(status)
}

/// 设置或清除当前打开的 DSP 弹窗所观测的实时遥测节点（短锁获取通道后无锁更新）。
#[tauri::command]
fn set_dsp_probe(
    state: tauri::State<'_, Arc<AppState>>,
    target: Option<DspNodeTarget>,
    node_id: Option<String>,
) -> Result<(), ServiceErrorBrief> {
    let channel = state
        .engine()
        .as_ref()
        .map(EngineService::dsp_probe_channel);
    if let Some(channel) = channel {
        let probe = target
            .zip(node_id)
            .map(|(target, node_id)| DspProbeTarget { target, node_id });
        channel.set_target(probe);
    }
    Ok(())
}

/// 轮询最新 DSP 实时遥测快照（短锁克隆通道后在锁外执行 FFT）。
#[tauri::command]
fn poll_dsp_telemetry(state: tauri::State<'_, Arc<AppState>>) -> DspTelemetrySnapshot {
    let channel = state
        .engine()
        .as_ref()
        .map(EngineService::dsp_probe_channel);
    channel.map(|ch| ch.poll()).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// 引擎与路由编辑命令
// ---------------------------------------------------------------------------

/// 启动引擎：使用当前编辑器暂存路由重建 EngineService 并启动。
#[tauri::command]
fn start_engine(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), ServiceErrorBrief> {
    log_line("start_engine: 收到启动引擎命令");
    let _operation = state.route_operation();
    {
        let repository = DeviceRepository::new().map_err(service_error_brief)?;
        let devices = repository.list_devices().map_err(service_error_brief)?;
        let mut graph = state.editor().draft().clone();
        let report = rebind_graph_endpoints(&mut graph, &devices);
        if report.changed() {
            state.replace_editor(RouteEditor::new(graph.clone()));
            let _ = persist_config(&state);
            emit_rebound_event(&app, &report);
        }
        validate_graph_endpoints_with_devices(&graph, &devices)?;
    }
    stop_network_bridge(&state);
    if let Some(old) = state.take_engine() {
        let _ = old.command(EngineCommand::Stop);
    }
    if let Err(err) = ensure_engine(&app, &state).map_err(service_error_brief) {
        let _ = state.restore_local_output_mute();
        return Err(err);
    }
    let engine_slot = state.engine();
    let engine = engine_slot.as_ref().expect("引擎已创建");
    if let Err(err) = engine
        .command(EngineCommand::Start)
        .map_err(service_error_brief)
    {
        drop(engine_slot);
        let _ = state.restore_local_output_mute();
        return Err(err);
    }
    drop(engine_slot);
    reconcile_local_output_mute(&state, true);
    state.bump();
    let bridge_state = state.inner().clone();
    spawn_network_bridge(app, bridge_state);
    Ok(())
}

/// 停止引擎。引擎尚未创建时返回错误。
#[tauri::command]
fn stop_engine(state: tauri::State<'_, Arc<AppState>>) -> Result<(), ServiceErrorBrief> {
    stop_network_bridge(&state);
    let engine = state.engine();
    let result = match engine.as_ref() {
        Some(engine) => engine
            .command(EngineCommand::Stop)
            .map_err(service_error_brief),
        None => Err(ServiceErrorBrief {
            category: "not_ready",
            message: "引擎尚未启动".into(),
            endpoint_id: None,
            hresult: None,
            hint: Some("请先启动引擎".into()),
        }),
    };
    drop(engine);
    let _ = state.restore_local_output_mute();
    if result.is_ok() {
        state.bump();
    }
    result
}

/// 从 Degraded/Reconnecting/Failed 手动触发重连。引擎尚未创建时返回错误。
#[tauri::command]
fn request_reconnect(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), ServiceErrorBrief> {
    {
        let engine = state.engine();
        match engine.as_ref() {
            Some(engine) => engine.request_reconnect().map_err(service_error_brief)?,
            None => {
                return Err(ServiceErrorBrief {
                    category: "not_ready",
                    message: "引擎尚未启动".into(),
                    endpoint_id: None,
                    hresult: None,
                    hint: Some("请先启动引擎".into()),
                });
            }
        }
    }
    state.bump();
    stop_network_bridge(&state);
    let bridge_state = state.inner().clone();
    spawn_network_bridge(app, bridge_state);
    Ok(())
}

/// 应用一次路由编辑（写入暂存图并校验；send 级编辑同步热更新运行中引擎）。
#[tauri::command]
fn apply_route_edit(
    state: tauri::State<'_, Arc<AppState>>,
    request: RouteEditRequest,
) -> Result<(), ServiceErrorBrief> {
    let _operation = state.route_operation();
    let mut next_editor = state.editor().clone();
    apply_request_to_editor(&mut next_editor, &request)?;
    forward_send_to_engine(&state, &request)?;
    state.replace_editor(next_editor);
    Ok(())
}

fn apply_request_to_editor(
    editor: &mut RouteEditor,
    request: &RouteEditRequest,
) -> Result<(), ServiceErrorBrief> {
    match request {
        RouteEditRequest::SetSourceName { id, display_name } => {
            apply_rename(editor, RenameTarget::Source, id, display_name.clone())
                .map_err(|e| ServiceErrorBrief::graph(e.to_string()))
        }
        RouteEditRequest::SetOutputChannelName { id, display_name } => apply_rename(
            editor,
            RenameTarget::OutputChannel,
            id,
            display_name.clone(),
        )
        .map_err(|e| ServiceErrorBrief::graph(e.to_string())),
        RouteEditRequest::SetExternalOutputName { id, display_name } => apply_rename(
            editor,
            RenameTarget::ExternalOutput,
            id,
            display_name.clone(),
        )
        .map_err(|e| ServiceErrorBrief::graph(e.to_string())),
        RouteEditRequest::ReplaceProcessSourceWithDevice {
            old_source_id,
            new_source_id,
            endpoint_id,
            display_name,
        } => {
            let repository = DeviceRepository::new().map_err(service_error_brief)?;
            let devices = repository.list_devices().map_err(service_error_brief)?;
            let device = validate_endpoint(
                &devices,
                &EndpointId(endpoint_id.clone()),
                DeviceFlow::Capture,
                display_name,
            )?;
            replace_process_source_with_device(
                editor,
                old_source_id,
                new_source_id,
                endpoint_id,
                &device.name,
                display_name,
            )
        }
        RouteEditRequest::RebindSourceDevice {
            id,
            kind,
            endpoint_id,
            device_name,
        } => {
            let (source_kind, expected_flow) = match kind.as_str() {
                "device_capture" => (SourceKind::DeviceCapture, DeviceFlow::Capture),
                "device_loopback" => (SourceKind::DeviceLoopback, DeviceFlow::Render),
                other => {
                    return Err(ServiceErrorBrief::graph(format!(
                        "硬件音源重绑不支持的类型: {other}"
                    )))
                }
            };
            let repository = DeviceRepository::new().map_err(service_error_brief)?;
            let devices = repository.list_devices().map_err(service_error_brief)?;
            let device = validate_endpoint(
                &devices,
                &EndpointId(endpoint_id.clone()),
                expected_flow,
                device_name,
            )?;
            let next_display_name = editor
                .draft()
                .sources
                .iter()
                .find(|s| s.id.0 == *id)
                .and_then(|s| {
                    let is_custom_alias = s
                        .device_name
                        .as_deref()
                        .is_some_and(|old| !s.display_name.trim().eq_ignore_ascii_case(old.trim()));
                    (!is_custom_alias).then(|| device.name.clone())
                });
            editor
                .apply(RouteEdit::RebindSourceDevice {
                    source_id: SourceId(id.clone()),
                    kind: source_kind,
                    endpoint_id: device.id.clone(),
                    device_name: device.name.clone(),
                    display_name: next_display_name,
                })
                .map_err(|e| ServiceErrorBrief::graph(e.to_string()))
        }
        RouteEditRequest::RebindExternalOutputDevice {
            id,
            endpoint_id,
            device_name,
        } => {
            let repository = DeviceRepository::new().map_err(service_error_brief)?;
            let devices = repository.list_devices().map_err(service_error_brief)?;
            let device = validate_endpoint(
                &devices,
                &EndpointId(endpoint_id.clone()),
                DeviceFlow::Render,
                device_name,
            )?;
            let next_display_name = editor
                .draft()
                .sinks
                .iter()
                .find(|s| s.id.0 == *id)
                .and_then(|s| {
                    let is_custom_alias = s
                        .device_name
                        .as_deref()
                        .is_some_and(|old| !s.display_name.trim().eq_ignore_ascii_case(old.trim()));
                    (!is_custom_alias).then(|| device.name.clone())
                });
            editor
                .apply(RouteEdit::RebindSinkDevice {
                    sink_id: SinkId(id.clone()),
                    endpoint_id: device.id.clone(),
                    device_name: device.name.clone(),
                    display_name: next_display_name,
                })
                .map_err(|e| ServiceErrorBrief::graph(e.to_string()))
        }
        RouteEditRequest::AddSource {
            kind,
            endpoint_id: Some(endpoint_id),
            display_name,
            ..
        } if kind == "device_capture" || kind == "device_loopback" => {
            let expected = if kind == "device_capture" {
                DeviceFlow::Capture
            } else {
                DeviceFlow::Render
            };
            let repository = DeviceRepository::new().map_err(service_error_brief)?;
            let devices = repository.list_devices().map_err(service_error_brief)?;
            let device = validate_endpoint(
                &devices,
                &EndpointId(endpoint_id.clone()),
                expected,
                display_name,
            )?;
            let mut edit =
                request_to_route_edit(request.clone()).map_err(ServiceErrorBrief::graph)?;
            if let RouteEdit::AddSource(ref mut spec) = edit {
                spec.device_name = Some(device.name.clone());
            }
            editor
                .apply(edit)
                .map_err(|e| ServiceErrorBrief::graph(e.to_string()))
        }
        RouteEditRequest::AddExternalOutput {
            endpoint_id,
            display_name,
            kind,
            ..
        } if kind.as_deref() != Some("vban") => {
            let repository = DeviceRepository::new().map_err(service_error_brief)?;
            let devices = repository.list_devices().map_err(service_error_brief)?;
            let device = validate_endpoint(
                &devices,
                &EndpointId(endpoint_id.clone()),
                DeviceFlow::Render,
                display_name,
            )?;
            let mut edit =
                request_to_route_edit(request.clone()).map_err(ServiceErrorBrief::graph)?;
            if let RouteEdit::AddSink(ref mut spec) = edit {
                spec.device_name = Some(device.name.clone());
            }
            editor
                .apply(edit)
                .map_err(|e| ServiceErrorBrief::graph(e.to_string()))
        }
        _ => {
            let edit = request_to_route_edit(request.clone()).map_err(ServiceErrorBrief::graph)?;
            editor
                .apply(edit)
                .map_err(|e| ServiceErrorBrief::graph(e.to_string()))
        }
    }
}

fn replace_process_source_with_device(
    editor: &mut RouteEditor,
    old_source_id: &str,
    new_source_id: &str,
    endpoint_id: &str,
    device_name: &str,
    display_name: &str,
) -> Result<(), ServiceErrorBrief> {
    let mut graph = editor.draft().clone();
    let source = graph
        .sources
        .iter_mut()
        .find(|source| source.id.0 == old_source_id)
        .ok_or_else(|| ServiceErrorBrief::graph(format!("source 不存在: {old_source_id}")))?;
    if source.kind != SourceKind::ProcessLoopback {
        return Err(ServiceErrorBrief::graph(format!(
            "source 不是 ProcessLoopback: {old_source_id}"
        )));
    }
    source.id = SourceId(new_source_id.to_owned());
    source.kind = SourceKind::DeviceCapture;
    source.endpoint_id = Some(EndpointId(endpoint_id.to_owned()));
    source.process_id = None;
    source.executable_path = None;
    source.device_name = Some(device_name.to_owned());
    source.display_name = display_name.to_owned();
    graph.dsp.rename_key(
        loopmaster_audio_core::DspNodeTarget::Source,
        old_source_id,
        new_source_id,
    );
    for send in &mut graph.sends {
        if let SendSpec::SourceToBus { source_id, .. } = send {
            if source_id.0 == old_source_id {
                *source_id = SourceId(new_source_id.to_owned());
            }
        }
    }
    graph
        .validate()
        .map_err(|error| ServiceErrorBrief::graph(error.to_string()))?;
    *editor = RouteEditor::new(graph);
    Ok(())
}

/// 将 send 级路由编辑转发给运行中的引擎，使其立即生效。
fn forward_send_to_engine(
    state: &AppState,
    request: &RouteEditRequest,
) -> Result<(), ServiceErrorBrief> {
    let command = match request {
        RouteEditRequest::SetSendEnabled { id, enabled } => Some(EngineCommand::SetSendEnabled {
            send_id: SendId(id.clone()),
            enabled: *enabled,
        }),
        RouteEditRequest::SetSendMuted { id, muted } => Some(EngineCommand::SetMuted {
            send_id: SendId(id.clone()),
            muted: *muted,
        }),
        RouteEditRequest::SetSendGain { id, gain_db } => Some(EngineCommand::SetGain {
            send_id: SendId(id.clone()),
            gain_db: *gain_db,
        }),
        RouteEditRequest::SetNodeDsp { target, id, dsp } => Some(EngineCommand::SetNodeDsp {
            target: *target,
            node_id: id.clone(),
            dsp: dsp.clone(),
        }),
        _ => None,
    };
    let Some(command) = command else {
        return Ok(());
    };
    let engine_slot = state.engine();
    let Some(engine) = engine_slot.as_ref() else {
        return Ok(());
    };
    if engine.status().state != AudioEngineState::Running {
        return Ok(());
    }
    engine.command(command).map_err(service_error_brief)?;
    drop(engine_slot);
    Ok(())
}

// ---------------------------------------------------------------------------
// 配置持久化与设置命令
// ---------------------------------------------------------------------------

#[tauri::command]
fn save_config(state: tauri::State<'_, Arc<AppState>>) -> Result<(), ServiceErrorBrief> {
    persist_config(&state)
}

/// 把当前编辑器草稿 + 全部预设 + 运行期设置 + 网络配置写入配置文件（原子写入）。
pub(crate) fn persist_config(state: &AppState) -> Result<(), ServiceErrorBrief> {
    let mut config = AppConfig::new(state.route_snapshot());
    let (presets, active_id) = state.presets_snapshot();
    config.presets = presets;
    config.active_preset_id = Some(active_id);
    let settings = state.settings().clone();
    config.ui_state.theme = settings.theme;
    config.ui_state.language = normalize_language(&settings.language).to_string();
    config.ui_state.start_on_boot = settings.start_on_boot;
    config.ui_state.launch_hidden = settings.launch_hidden;
    config.ui_state.mute_local_output = settings.mute_local_output;

    if let Ok(existing) = AppConfig::load_from(state.config_path()) {
        config.network = existing.network;
    }
    let identity = state.identity().clone();
    if !identity.node_id.is_empty() {
        config.network.node_id = Some(identity.node_id);
    }
    if !identity.device_name.is_empty() {
        config.network.device_name = Some(identity.device_name);
    }
    config.network.network_enabled = identity.network_enabled;
    if identity.web_port > 0 {
        config.network.web_port = identity.web_port;
    }
    config.network.require_pairing = state.require_pairing();

    config
        .save_to(state.config_path())
        .map_err(config_error_brief)
}

#[tauri::command]
fn load_config(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<bool, ServiceErrorBrief> {
    let mut config = match AppConfig::load_from(state.config_path()) {
        Ok(config) => config,
        Err(ConfigError::NotFound(_)) => return Ok(false),
        Err(e) => return Err(config_error_brief(e)),
    };
    config.ensure_presets();
    state.load_presets_from_config(&config);
    let report = match DeviceRepository::new().and_then(|repo| repo.list_devices()) {
        Ok(devices) => rebind_graph_endpoints(&mut config.graph, &devices),
        Err(err) => {
            log_line(&format!("load_config: 设备枚举失败，跳过自动重绑: {err}"));
            RebindReport::default()
        }
    };
    state.replace_editor(RouteEditor::new(config.graph));
    if report.changed() {
        let _ = persist_config(&state);
        emit_rebound_event(&app, &report);
    }
    Ok(true)
}

// ---------------------------------------------------------------------------
// 多场景预设命令
// ---------------------------------------------------------------------------

/// 预设切换/变更结果报告。
#[derive(Clone, Debug, serde::Serialize)]
pub struct PresetSwitchReport {
    pub active_preset_id: String,
    pub active_preset_name: String,
    pub presets: Vec<PresetSummary>,
    pub engine_restarted: bool,
    pub engine_stopped_reason: Option<String>,
}

fn current_engine_running(state: &AppState) -> bool {
    state
        .engine()
        .as_ref()
        .is_some_and(|engine| engine.status().state == AudioEngineState::Running)
}

fn build_preset_report(
    state: &AppState,
    engine_restarted: bool,
    engine_stopped_reason: Option<String>,
) -> PresetSwitchReport {
    let presets = state.preset_summaries();
    let active_preset_id = state.active_preset_id();
    let active_preset_name = presets
        .iter()
        .find(|p| p.id == active_preset_id)
        .map(|p| p.name.clone())
        .unwrap_or_default();
    PresetSwitchReport {
        active_preset_id,
        active_preset_name,
        presets,
        engine_restarted,
        engine_stopped_reason,
    }
}

/// 在调用方已持有 `route_operation()` 且编辑器已切到目标预设图后，执行重绑、落盘与引擎重载。
fn finalize_activated_preset(
    app: &tauri::AppHandle,
    state: &Arc<AppState>,
    was_running: bool,
) -> Result<PresetSwitchReport, ServiceErrorBrief> {
    let mut graph = state.route_snapshot();
    let devices_opt = match DeviceRepository::new().and_then(|repo| repo.list_devices()) {
        Ok(devices) => {
            let report = rebind_graph_endpoints(&mut graph, &devices);
            if report.changed() {
                state.replace_editor(RouteEditor::new(graph.clone()));
                emit_rebound_event(app, &report);
            }
            Some(devices)
        }
        Err(err) => {
            log_line(&format!("switch_preset: 设备枚举失败，跳过自动重绑: {err}"));
            None
        }
    };
    persist_config(state)?;

    if !was_running {
        return Ok(build_preset_report(state, false, None));
    }

    stop_network_bridge(state);
    if let Some(old) = state.take_engine() {
        let _ = old.command(EngineCommand::Stop);
    }

    if graph.sources.is_empty() || graph.sinks.is_empty() || graph.sends.is_empty() {
        let _ = state.restore_local_output_mute();
        state.bump();
        return Ok(build_preset_report(
            state,
            false,
            Some("目标预设尚未配置完整路由".into()),
        ));
    }

    if let Some(devices) = devices_opt.as_deref() {
        if let Err(err) = validate_graph_endpoints_with_devices(&graph, devices) {
            let _ = state.restore_local_output_mute();
            state.bump();
            return Ok(build_preset_report(state, false, Some(err.message)));
        }
    }

    if let Err(err) = ensure_engine(app, state).map_err(service_error_brief) {
        let _ = state.restore_local_output_mute();
        state.bump();
        return Ok(build_preset_report(state, false, Some(err.message)));
    }
    let start_res = {
        let engine_slot = state.engine();
        engine_slot
            .as_ref()
            .expect("引擎已创建")
            .command(EngineCommand::Start)
            .map_err(service_error_brief)
    };
    if let Err(err) = start_res {
        let _ = state.restore_local_output_mute();
        state.bump();
        return Ok(build_preset_report(state, false, Some(err.message)));
    }

    reconcile_local_output_mute(state, true);
    state.bump();
    spawn_network_bridge(app.clone(), state.clone());
    Ok(build_preset_report(state, true, None))
}

fn switch_preset_impl(
    app: &tauri::AppHandle,
    state: &Arc<AppState>,
    preset_id: &str,
) -> Result<PresetSwitchReport, ServiceErrorBrief> {
    let _operation = state.route_operation();
    let was_running = current_engine_running(state);
    state
        .select_preset(preset_id)
        .map_err(service_error_brief)?;
    finalize_activated_preset(app, state, was_running)
}

#[tauri::command]
fn list_presets(state: tauri::State<'_, Arc<AppState>>) -> Vec<PresetSummary> {
    state.preset_summaries()
}

#[tauri::command]
fn switch_preset(
    preset_id: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<PresetSwitchReport, ServiceErrorBrief> {
    switch_preset_impl(&app, state.inner(), &preset_id)
}

#[tauri::command]
fn create_preset(
    name: String,
    from_current: bool,
    activate: bool,
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<PresetSwitchReport, ServiceErrorBrief> {
    let _operation = state.route_operation();
    let created = state
        .create_preset(name, from_current)
        .map_err(service_error_brief)?;
    if activate {
        let was_running = current_engine_running(&state);
        state
            .select_preset(&created.id)
            .map_err(service_error_brief)?;
        return finalize_activated_preset(&app, state.inner(), was_running);
    }
    persist_config(&state)?;
    Ok(build_preset_report(&state, false, None))
}

#[tauri::command]
fn duplicate_preset(
    source_id: String,
    name: Option<String>,
    activate: bool,
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<PresetSwitchReport, ServiceErrorBrief> {
    let _operation = state.route_operation();
    let created = state
        .duplicate_preset(&source_id, name)
        .map_err(service_error_brief)?;
    if activate {
        let was_running = current_engine_running(&state);
        state
            .select_preset(&created.id)
            .map_err(service_error_brief)?;
        return finalize_activated_preset(&app, state.inner(), was_running);
    }
    persist_config(&state)?;
    Ok(build_preset_report(&state, false, None))
}

#[tauri::command]
fn rename_preset(
    preset_id: String,
    name: String,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<Vec<PresetSummary>, ServiceErrorBrief> {
    let _operation = state.route_operation();
    state
        .rename_preset(&preset_id, name)
        .map_err(service_error_brief)?;
    persist_config(&state)?;
    Ok(state.preset_summaries())
}

#[tauri::command]
fn delete_preset(
    preset_id: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<PresetSwitchReport, ServiceErrorBrief> {
    let _operation = state.route_operation();
    let was_running = current_engine_running(&state);
    let switched_to = state
        .delete_preset(&preset_id)
        .map_err(service_error_brief)?;
    if switched_to.is_some() {
        return finalize_activated_preset(&app, state.inner(), was_running);
    }
    persist_config(&state)?;
    Ok(build_preset_report(&state, false, None))
}

#[tauri::command]
fn get_settings(state: tauri::State<'_, Arc<AppState>>) -> AppSettings {
    state.settings().clone()
}

#[tauri::command]
fn update_settings(
    theme: Option<String>,
    language: Option<String>,
    start_on_boot: Option<bool>,
    launch_hidden: Option<bool>,
    mute_local_output: Option<bool>,
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<AppSettings, ServiceErrorBrief> {
    let previous = state.settings().clone();
    let mut settings = previous.clone();
    if let Some(t) = theme {
        settings.theme = if t == "dark" {
            "dark".into()
        } else {
            "light".into()
        };
    }
    if let Some(lang) = language {
        settings.language = normalize_language(&lang).to_string();
    }
    if let Some(v) = start_on_boot {
        if v != previous.start_on_boot {
            set_autostart(&app, v)?;
        }
        settings.start_on_boot = v;
    }
    if let Some(v) = launch_hidden {
        settings.launch_hidden = v;
    }
    if let Some(v) = mute_local_output {
        settings.mute_local_output = v;
    }
    if let Err(error) = settings.save_to_config(state.config_path()) {
        if settings.start_on_boot != previous.start_on_boot {
            let _ = set_autostart(&app, previous.start_on_boot);
        }
        return Err(config_error_brief(error));
    }
    state.store_settings(settings.clone());
    if settings.mute_local_output != previous.mute_local_output {
        reconcile_local_output_mute(&state, current_engine_running(&state));
    }
    if settings.language != previous.language {
        tray::update_tray_language(&app, &settings.language);
    }
    if let Some(window) = app.get_webview_window("main") {
        window_style::apply_window_chrome(&window, settings.theme == "dark");
    }
    Ok(settings)
}

fn set_autostart(app: &tauri::AppHandle, enabled: bool) -> Result<(), ServiceErrorBrief> {
    let auto = app.autolaunch();
    let result = if enabled {
        auto.enable()
    } else {
        auto.disable()
    };
    result.map_err(|error| ServiceErrorBrief {
        category: "autostart",
        message: format!("更新开机自启失败: {error}"),
        endpoint_id: None,
        hresult: None,
        hint: Some("请检查系统权限后重试".into()),
    })
}

#[derive(Clone, Copy)]
enum RenameTarget {
    Source,
    OutputChannel,
    ExternalOutput,
}

fn apply_rename(
    editor: &mut RouteEditor,
    target: RenameTarget,
    id: &str,
    display_name: String,
) -> Result<(), RouteGraphError> {
    let mut graph = editor.draft().clone();
    let mut found = false;
    match target {
        RenameTarget::Source => {
            for source in graph.sources.iter_mut() {
                if source.id.0 == id {
                    source.display_name = display_name;
                    found = true;
                    break;
                }
            }
        }
        RenameTarget::OutputChannel => {
            for bus in graph.buses.iter_mut() {
                if bus.id.0 == id {
                    bus.display_name = display_name;
                    found = true;
                    break;
                }
            }
        }
        RenameTarget::ExternalOutput => {
            for sink in graph.sinks.iter_mut() {
                if sink.id.0 == id {
                    sink.display_name = display_name;
                    found = true;
                    break;
                }
            }
        }
    }
    if !found {
        return Err(match target {
            RenameTarget::Source => RouteGraphError::MissingSource(id.to_owned()),
            RenameTarget::OutputChannel => RouteGraphError::MissingBus(id.to_owned()),
            RenameTarget::ExternalOutput => RouteGraphError::MissingSink(id.to_owned()),
        });
    }
    graph.validate()?;
    *editor = RouteEditor::new(graph);
    Ok(())
}

// ---------------------------------------------------------------------------
// 入口
// ---------------------------------------------------------------------------

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .setup(|app| {
            let handle = app.handle().clone();
            let config_path = resolve_config_path(&handle);
            let settings = AppSettings::load_from_config(&config_path);
            let state = Arc::new(AppState::new(config_path));
            state.store_settings(settings.clone());
            app.manage(state);

            let managed = app.state::<Arc<AppState>>().inner().clone();
            {
                let hook_app = app.handle().clone();
                let hook_state = managed.clone();
                managed.set_preset_switch_hook(Arc::new(move |preset_id| {
                    switch_preset_impl(&hook_app, &hook_state, preset_id)
                        .map(|_| ())
                        .map_err(|err| ServiceError::Rejected {
                            reason: err.message,
                        })
                }));
            }
            {
                let identity = ensure_node_identity(&managed);
                let handle = app.handle().clone();
                start_browser(handle.clone(), &managed);
                if identity.network_enabled {
                    let _ = start_advertising(handle, &managed);
                    if let Err(error) = start_web_console(&managed) {
                        log_line(&format!("启动恢复: Web 控制台启动失败: {error:?}"));
                    }
                }
            }

            let tray_ok = tray::setup_tray(app, &settings.language).is_ok();
            if !tray_ok {
                eprintln!("创建系统托盘失败");
            }

            if let Ok(os_autostart) = app.autolaunch().is_enabled() {
                if os_autostart != settings.start_on_boot {
                    if let Err(err) = set_autostart(app.handle(), settings.start_on_boot) {
                        log_line(&format!("启动对账自启状态失败: {}", err.message));
                    }
                }
            }

            if let Some(window) = app.get_webview_window("main") {
                window_style::apply_window_chrome(&window, settings.theme == "dark");
                let win = window.clone();
                let close_state = app.state::<Arc<AppState>>().inner().clone();
                window.on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        if tray_ok {
                            api.prevent_close();
                            if let Err(e) = win.hide() {
                                eprintln!("隐藏窗口失败: {e}");
                            }
                        } else {
                            shutdown_app_resources(&close_state);
                        }
                    }
                });

                if !(settings.launch_hidden && tray_ok) {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }

            spawn_revision_forwarder(app.handle().clone(), app.state::<Arc<AppState>>().inner());
            spawn_process_watcher(
                app.handle().clone(),
                app.state::<Arc<AppState>>().inner().clone(),
            );
            spawn_monitor_tap_pump(app.state::<Arc<AppState>>().inner().clone());

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_version,
            check_latest_release,
            network::get_node_identity,
            network::get_network_nodes,
            firewall::check_network_firewall,
            firewall::enable_network_firewall,
            network::get_local_ca_status,
            network::install_local_ca,
            network::remove_local_ca,
            network::start_pairing,
            network::stop_pairing,
            network::get_pairing_status,
            network::list_trusted_devices,
            network::forget_device,
            network::reset_trust,
            network::get_pairing_required,
            network::set_pairing_required,
            network::add_manual_vban_node,
            network::set_network_enabled,
            list_devices,
            list_audio_processes,
            get_route_snapshot,
            get_engine_state,
            get_engine_stats,
            set_dsp_probe,
            poll_dsp_telemetry,
            start_engine,
            stop_engine,
            request_reconnect,
            apply_route_edit,
            process_icon_data_uri,
            save_config,
            load_config,
            list_presets,
            switch_preset,
            create_preset,
            duplicate_preset,
            rename_preset,
            delete_preset,
            get_settings,
            update_settings,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

// ---------------------------------------------------------------------------
// 单元测试（不依赖真实设备）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use loopmaster_app_service::NodeIdentityBrief;
    use loopmaster_audio_core::{BusId, BusSpec, SinkId, SinkSpec, SourceSpec};

    #[test]
    fn parse_latest_release_tag_strips_query_and_fragment() {
        assert_eq!(
            parse_latest_release_tag("https://github.com/Almostii/LoopMaster/releases/tag/v1.2.3"),
            Some("v1.2.3".to_owned())
        );
        assert_eq!(
            parse_latest_release_tag(
                "https://github.com/Almostii/LoopMaster/releases/tag/v1.2.3-beta.1/?ref=nav#assets"
            ),
            Some("v1.2.3-beta.1".to_owned())
        );
        assert_eq!(
            parse_latest_release_tag("https://github.com/Almostii/LoopMaster/releases"),
            None
        );
        assert_eq!(
            parse_latest_release_tag("https://github.com/Almostii/LoopMaster/releases/tag/"),
            None
        );
    }

    fn sample_graph() -> RouteGraph {
        RouteGraph {
            sources: vec![SourceSpec {
                id: SourceId("src-a".into()),
                kind: SourceKind::ProcessLoopback,
                endpoint_id: None,
                process_id: Some(42),
                executable_path: Some("C:/app-a.exe".into()),
                stream_name: None,
                device_name: None,
                display_name: "应用 A".into(),
            }],
            buses: vec![BusSpec {
                id: BusId("ch-1".into()),
                display_name: "输出通道 1".into(),
            }],
            sinks: vec![SinkSpec {
                id: SinkId("out-1".into()),
                endpoint_id: EndpointId("endpoint-1".into()),
                display_name: "扬声器".into(),
                kind: SinkKind::Device,
                stream_name: None,
                remote_addr: None,
                device_name: None,
            }],
            sends: vec![
                SendSpec::SourceToBus {
                    id: SendId("s1".into()),
                    source_id: SourceId("src-a".into()),
                    bus_id: BusId("ch-1".into()),
                    gain_db: -3.0,
                    muted: true,
                    enabled: true,
                    channel_map: Vec::new(),
                },
                SendSpec::BusToSink {
                    id: SendId("s2".into()),
                    bus_id: BusId("ch-1".into()),
                    sink_id: SinkId("out-1".into()),
                    gain_db: 0.0,
                    muted: false,
                    enabled: false,
                    channel_map: vec![(0, 0)],
                },
            ],
            dsp: Default::default(),
        }
    }

    #[test]
    fn snapshot_projects_route_profile_model() {
        let graph = sample_graph();
        let snap = RouteProfileSnapshot::from_graph(&graph);
        assert_eq!(snap.sources.len(), 1);
        assert_eq!(snap.sources[0].id, "src-a");
        assert_eq!(snap.sources[0].kind, "process_loopback");
        assert_eq!(snap.sources[0].process_id, Some(42));
        assert_eq!(snap.output_channels.len(), 1);
        assert_eq!(snap.output_channels[0].id, "ch-1");
        assert_eq!(snap.external_outputs.len(), 1);
        assert_eq!(snap.external_outputs[0].endpoint_id, "endpoint-1");
        assert!(!snap.sources[0].dsp.enabled);
        assert_eq!(snap.sends.len(), 2);
    }

    #[test]
    fn set_node_dsp_maps_to_route_editor_and_snapshot() {
        let mut cfg = loopmaster_audio_core::NodeDspConfig {
            enabled: true,
            ..Default::default()
        };
        cfg.hpf.enabled = true;
        cfg.eq.enabled = true;
        cfg.eq.bands[2].gain_db = 3.0;
        let edit = request_to_route_edit(RouteEditRequest::SetNodeDsp {
            target: loopmaster_audio_core::DspNodeTarget::Source,
            id: "src-a".into(),
            dsp: cfg.clone(),
        })
        .unwrap();
        let mut editor = RouteEditor::new(sample_graph());
        editor.apply(edit).unwrap();
        let snap = RouteProfileSnapshot::from_graph(editor.draft());
        assert_eq!(snap.sources[0].dsp, cfg);
    }

    #[test]
    fn snapshot_keeps_send_fields() {
        let graph = sample_graph();
        let snap = RouteProfileSnapshot::from_graph(&graph);
        assert_eq!(snap.sends.len(), 2);

        let s1 = snap.sends.iter().find(|s| s.id == "s1").unwrap();
        assert_eq!(s1.source.as_deref(), Some("src-a"));
        assert_eq!(s1.output_channel.as_deref(), Some("ch-1"));
        assert!(s1.external_output.is_none());
        assert!(s1.muted);
        assert_eq!(s1.gain_db, -3.0);

        let s2 = snap.sends.iter().find(|s| s.id == "s2").unwrap();
        assert!(s2.source.is_none());
        assert_eq!(s2.output_channel.as_deref(), Some("ch-1"));
        assert_eq!(s2.external_output.as_deref(), Some("out-1"));
        assert!(!s2.enabled);
        assert_eq!(s2.channel_map, vec![[0, 0]]);
    }

    #[test]
    fn add_and_remove_edit_maps_to_route_editor() {
        let mut editor = RouteEditor::new(RouteGraph::default());
        editor
            .apply(
                request_to_route_edit(RouteEditRequest::AddSource {
                    id: "src-a".into(),
                    kind: "process_loopback".into(),
                    display_name: "应用 A".into(),
                    endpoint_id: None,
                    process_id: Some(42),
                    executable_path: Some("C:/app-a.exe".into()),
                    stream_name: None,
                })
                .unwrap(),
            )
            .unwrap();
        assert_eq!(editor.draft().sources.len(), 1);

        editor
            .apply(
                request_to_route_edit(RouteEditRequest::AddOutputChannel {
                    id: "ch-1".into(),
                    display_name: "通道 1".into(),
                })
                .unwrap(),
            )
            .unwrap();
        editor
            .apply(
                request_to_route_edit(RouteEditRequest::AddExternalOutput {
                    id: "out-1".into(),
                    endpoint_id: "endpoint-1".into(),
                    display_name: "扬声器".into(),
                    kind: None,
                    stream_name: None,
                    remote_addr: None,
                })
                .unwrap(),
            )
            .unwrap();

        editor
            .apply(
                request_to_route_edit(RouteEditRequest::AddSend {
                    id: "s1".into(),
                    source_id: "src-a".into(),
                    output_channel_id: "ch-1".into(),
                })
                .unwrap(),
            )
            .unwrap();
        editor
            .apply(
                request_to_route_edit(RouteEditRequest::AddSendToOutput {
                    id: "s2".into(),
                    output_channel_id: "ch-1".into(),
                    external_output_id: "out-1".into(),
                })
                .unwrap(),
            )
            .unwrap();
        assert_eq!(editor.draft().sends.len(), 2);

        editor
            .apply(
                request_to_route_edit(RouteEditRequest::SetSendMuted {
                    id: "s1".into(),
                    muted: true,
                })
                .unwrap(),
            )
            .unwrap();
        assert!(editor.draft().sends[0].muted());

        assert!(editor.commit().is_ok());

        editor
            .apply(
                request_to_route_edit(RouteEditRequest::RemoveSource { id: "src-a".into() })
                    .unwrap(),
            )
            .unwrap();
        assert!(editor.draft().sources.is_empty());
    }

    #[test]
    fn set_send_channel_map_maps_to_route_editor() {
        let mut editor = RouteEditor::new(sample_graph());
        editor
            .apply(
                request_to_route_edit(RouteEditRequest::SetSendChannelMap {
                    id: "s1".into(),
                    channel_map: vec![[0, 1], [1, 0]],
                })
                .unwrap(),
            )
            .unwrap();
        let s1 = editor
            .draft()
            .sends
            .iter()
            .find(|s| s.id() == &SendId("s1".into()))
            .unwrap();
        assert_eq!(s1.channel_map(), &[(0, 1), (1, 0)]);
    }

    #[test]
    fn rename_source_rebuilds_editor_display_name() {
        let mut editor = RouteEditor::new(sample_graph());
        apply_rename(
            &mut editor,
            RenameTarget::Source,
            "src-a",
            "改名应用".into(),
        )
        .unwrap();
        let graph = editor.draft();
        assert_eq!(graph.sources.len(), 1);
        assert_eq!(graph.sources[0].display_name, "改名应用");
        assert_eq!(graph.sends.len(), 2);
        assert_eq!(graph.buses[0].id, BusId("ch-1".into()));
    }

    #[test]
    fn rename_output_channel_and_external_output_rebuild_display_name() {
        let mut editor = RouteEditor::new(sample_graph());
        apply_rename(
            &mut editor,
            RenameTarget::OutputChannel,
            "ch-1",
            "主通道".into(),
        )
        .unwrap();
        assert_eq!(editor.draft().buses[0].display_name, "主通道");

        apply_rename(
            &mut editor,
            RenameTarget::ExternalOutput,
            "out-1",
            "主扬声器".into(),
        )
        .unwrap();
        assert_eq!(editor.draft().sinks[0].display_name, "主扬声器");
        assert_eq!(editor.draft().sends.len(), 2);
    }

    #[test]
    fn rename_missing_node_is_rejected_without_replacing_editor() {
        let mut editor = RouteEditor::new(sample_graph());
        let before = editor.draft().clone();
        let error =
            apply_rename(&mut editor, RenameTarget::Source, "ghost", "x".into()).unwrap_err();
        assert_eq!(error, RouteGraphError::MissingSource("ghost".into()));
        assert_eq!(editor.draft(), &before);
    }

    #[test]
    fn unknown_source_kind_is_rejected() {
        let error = request_to_route_edit(RouteEditRequest::AddSource {
            id: "x".into(),
            kind: "bogus".into(),
            display_name: "x".into(),
            endpoint_id: None,
            process_id: None,
            executable_path: None,
            stream_name: None,
        });
        assert!(error.is_err());
    }

    #[test]
    fn process_source_replacement_preserves_send_parameters_atomically() {
        let mut editor = RouteEditor::new(sample_graph());
        replace_process_source_with_device(
            &mut editor,
            "src-a",
            "src-device",
            "capture-endpoint",
            "虚拟麦克风",
            "虚拟麦克风",
        )
        .unwrap();

        let graph = editor.draft();
        let source = &graph.sources[0];
        assert_eq!(source.id, SourceId("src-device".into()));
        assert_eq!(source.kind, SourceKind::DeviceCapture);
        assert_eq!(
            source.endpoint_id,
            Some(EndpointId("capture-endpoint".into()))
        );
        assert_eq!(source.process_id, None);
        assert_eq!(source.executable_path, None);

        let send = graph
            .sends
            .iter()
            .find(|send| send.id() == &SendId("s1".into()))
            .unwrap();
        assert!(matches!(
            send,
            SendSpec::SourceToBus { source_id, .. }
                if source_id == &SourceId("src-device".into())
        ));
        assert_eq!(send.gain_db(), -3.0);
        assert!(send.muted());
        assert!(send.enabled());
    }

    #[test]
    fn invalid_process_source_replacement_keeps_original_graph() {
        let mut editor = RouteEditor::new(sample_graph());
        let before = editor.draft().clone();
        assert!(replace_process_source_with_device(
            &mut editor,
            "missing",
            "src-device",
            "capture-endpoint",
            "虚拟麦克风",
            "虚拟麦克风",
        )
        .is_err());
        assert_eq!(editor.draft(), &before);
    }

    #[test]
    fn persist_config_preserves_network_config_and_pairing() {
        let dir = std::env::temp_dir().join(format!("lm-persist-net-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let config_path = dir.join("config.json");

        let state = AppState::new(config_path.clone());
        state.store_identity(NodeIdentityBrief {
            node_id: "node-uuid-1234".into(),
            device_name: "Studio-PC".into(),
            network_enabled: true,
            web_port: 8920,
            addresses: vec!["192.168.1.10".into()],
        });
        state.set_require_pairing(true).unwrap();

        persist_config(&state).unwrap();

        let loaded = AppConfig::load_from(&config_path).unwrap();
        assert_eq!(loaded.network.node_id.as_deref(), Some("node-uuid-1234"));
        assert_eq!(loaded.network.device_name.as_deref(), Some("Studio-PC"));
        assert!(loaded.network.network_enabled);
        assert_eq!(loaded.network.web_port, 8920);
        assert!(loaded.network.require_pairing);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn persist_config_preserves_multiple_presets_and_active_id() {
        let dir =
            std::env::temp_dir().join(format!("lm-persist-presets-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let config_path = dir.join("config.json");

        let state = AppState::new(config_path.clone());
        let p2 = state.create_preset("直播推流".into(), false).unwrap();
        state.select_preset(&p2.id).unwrap();
        persist_config(&state).unwrap();

        let loaded = AppConfig::load_from(&config_path).unwrap();
        assert_eq!(loaded.presets.len(), 2);
        assert_eq!(loaded.active_preset_id.as_deref(), Some(p2.id.as_str()));
        assert!(loaded.presets.iter().any(|p| p.name == "直播推流"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn persist_config_preserves_language_and_mute_local_output() {
        let dir =
            std::env::temp_dir().join(format!("lm-persist-settings-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let config_path = dir.join("config.json");

        let state = AppState::new(config_path.clone());
        state.store_settings(AppSettings {
            theme: "dark".into(),
            language: "ja".into(),
            start_on_boot: true,
            launch_hidden: false,
            mute_local_output: true,
        });
        persist_config(&state).unwrap();

        let loaded = AppConfig::load_from(&config_path).unwrap();
        assert_eq!(loaded.ui_state.theme(), "dark");
        assert_eq!(loaded.ui_state.language(), "ja");
        assert!(loaded.ui_state.mute_local_output);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
