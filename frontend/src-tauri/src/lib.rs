//! LoopMaster 前端 Tauri 壳层 — command/event 适配层。
//!
//! 这是前端与 Rust 应用服务（app-service）之间的唯一命令/事件边界。React
//! 只维护展示模型和用户意图；WASAPI 枚举、引擎控制都在 Tauri command 执行
//! 的后台线程完成，不阻塞 UI 主线程，也不把实时音频结构暴露给前端。
//!
//! 本阶段（阶段 B/C）实现命令/事件闭环：
//! - 只读命令：`list_devices`、`list_audio_processes`、`get_route_snapshot`；
//! - 引擎控制：`start_engine`、`stop_engine`、`request_reconnect`、
//!   `apply_route_edit`（拓扑变化会返回“需要重启”）；
//! - 路由增强（阶段 C）：`set_source_name`、`set_output_channel_name`、
//!   `set_external_output_name`（节点重命名，在壳层通过重建编辑图实现）、
//!   `set_send_channel_map`（send 通道映射）；
//! - 事件：`engine-state-changed`、`engine-stats-changed`、
//!   `device-lost`、`device-restored`、`service-error`。

use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use serde::{Deserialize, Serialize};
use tauri::Manager;

use loopmaster_app_service::{local_ipv4_addresses, AppSettings, NodeIdentityBrief};
use loopmaster_app_service::{AppConfig, ConfigError, DeviceCompatibility, DeviceStatus};
use loopmaster_app_service::{
    CaTrustStatus, DeviceFlow, DeviceModel, DeviceRepository, DeviceSummary, EngineCommand,
    EngineService, NetworkBridge, NetworkDiscovery, NetworkEvent, NodeIdentity, NodeInfo, NodeMeta,
    PairingInfo, ProcessModel, ProcessRepository, RouteEdit, RouteEditor, ServiceError,
    ServiceEvent, StateHub, WebServerConfig, CAPS_VBAN_AUDIO, DEFAULT_METER_HZ, DEFAULT_WEB_PORT,
    VBAN_SERVICE_PORT,
};
use loopmaster_audio_core::{
    BusId, BusSpec, EndpointId, RouteGraph, RouteGraphError, SendId, SendSpec, SinkId, SinkKind,
    SinkSpec, SourceId, SourceKind, SourceSpec,
};
use loopmaster_audio_windows::{AudioEngineState, AudioEngineStats, AudioEngineStatus};
use tauri::menu::{Menu, MenuItem};
use tauri::path::BaseDirectory;
use tauri::tray::TrayIconBuilder;
use tauri::Emitter;
use tauri_plugin_autostart::ManagerExt;

// ---------------------------------------------------------------------------
// 前端 DTO（稳定、可审查，不直接暴露 Windows/引擎内部类型）
// ---------------------------------------------------------------------------

/// 设备概要。
#[derive(Clone, Serialize)]
struct DeviceBrief {
    id: String,
    name: String,
    flow: &'static str,
    category: &'static str,
    compatibility: String,
    status: String,
    format_description: Option<String>,
}

/// 音频进程概要（Process Loopback 目标）。
#[derive(Clone, Serialize)]
struct ProcessBrief {
    pid: u32,
    name: String,
    executable_path: Option<String>,
}

/// 网络防火墙检测结果。
#[derive(Clone, Serialize)]
struct FirewallCheckResult {
    /// UDP 6980 端口当前是否可绑定（未被占用）。
    port_available: bool,
    /// 三条放行规则是否都已存在（VBAN UDP + Web TCP + 监听媒体 WebRTC UDP）。
    rule_exists: bool,
    /// VBAN（UDP 6980）入站规则是否存在。
    vban_rule_exists: bool,
    /// Web 控制台（TCP）入站规则是否存在。
    web_rule_exists: bool,
    /// 监听媒体（WebRTC，程序级 UDP）入站规则是否存在。
    webrtc_rule_exists: bool,
    /// 防火墙检测是否成功（平台支持）。
    checked: bool,
    /// 面向用户的引导信息。
    message: String,
}

/// VBAN（UDP 6980）入站放行规则名。
///
/// **规则名不能含空格**：netsh 会把 `name=LoopMaster VBAN` 截断成
/// `LoopMaster`，历史版本因此创建出多条同名规则、两条协议无法区分，
/// 且检查永远匹配不到（每次都重复弹 UAC）。
const FW_RULE_VBAN_UDP: &str = "LoopMaster-VBAN-UDP";
/// Web 控制台（TCP）入站放行规则名，同样不含空格。
const FW_RULE_WEB_TCP: &str = "LoopMaster-Web-TCP";
/// 历史遗留规则名（含空格被 netsh 截断产物），放行时一并清理。
const FW_RULE_LEGACY: &str = "LoopMaster";
/// 监听媒体（WebRTC）程序级 UDP 放行规则名。
///
/// WebRTC 音频走随机 UDP 端口，无法按端口放行，只能按程序路径放行；
/// 规则挂在当前可执行文件上，开发版与安装版各自独立成规则。
const FW_RULE_WEBRTC_UDP: &str = "LoopMaster-WebRTC-UDP";

/// WebRTC 媒体 UDP 程序级放行命令（纯 netsh 命令，不含 PowerShell 管道，供用户手动复制）。
fn webrtc_udp_rule_command_raw() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!(
        "netsh advfirewall firewall add rule name=\"{FW_RULE_WEBRTC_UDP}\" dir=in action=allow protocol=UDP program=\"{}\" profile=any",
        exe.display()
    ))
}

/// PowerShell 单引号字面量转义（`'` → `''`），防止路径含单引号导致语法错误或命令注入。
fn ps_single_quote_escape(text: &str) -> String {
    text.replace('\'', "''")
}

/// WebRTC 媒体 UDP 程序级放行命令（用于提权 PowerShell 脚本，使用单引号防止 `$`/反引号展开）。
fn webrtc_udp_rule_ps_command() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let escaped = ps_single_quote_escape(&exe.display().to_string());
    Some(format!(
        "& netsh advfirewall firewall add rule 'name={FW_RULE_WEBRTC_UDP}' 'dir=in' 'action=allow' 'protocol=UDP' 'program={escaped}' 'profile=any' | Out-Null"
    ))
}

/// 局域网发现的 VBAN 节点概要。
#[derive(Clone, Serialize)]
struct NetworkNodeBrief {
    node_id: String,
    name: String,
    addresses: Vec<String>,
    port: u16,
    sample_rate: u32,
    channels: u8,
    caps: String,
}

impl NetworkNodeBrief {
    fn from_node(node: &NodeInfo) -> Self {
        Self {
            node_id: node.node_id.clone(),
            name: node.name.clone(),
            addresses: node.addresses.iter().map(|ip| ip.to_string()).collect(),
            port: node.port,
            sample_rate: node.sample_rate,
            channels: node.channels,
            caps: node.caps.clone(),
        }
    }
}

/// send（连接）视图模型，覆盖启用/静音/增益/通道映射。
#[derive(Clone, Serialize)]
struct SendBrief {
    id: String,
    source: Option<String>,
    output_channel: Option<String>,
    external_output: Option<String>,
    enabled: bool,
    muted: bool,
    gain_db: f32,
    channel_map: Vec<[u16; 2]>,
}

/// Route Profile 视图模型：Sources、Output Channels、External Outputs。
/// 不暴露内部 Bus/Sink 为产品概念，但 send 需能指回其两端。
#[derive(Clone, Serialize)]
struct RouteProfileSnapshot {
    sources: Vec<SourceBrief>,
    output_channels: Vec<ChannelBrief>,
    external_outputs: Vec<ExternalOutputBrief>,
    sends: Vec<SendBrief>,
}

#[derive(Clone, Serialize)]
struct SourceBrief {
    id: String,
    kind: String,
    display_name: String,
    endpoint_id: Option<String>,
    process_id: Option<u32>,
    #[serde(default)]
    executable_path: Option<String>,
}

#[derive(Clone, Serialize)]
struct ChannelBrief {
    id: String,
    display_name: String,
}

#[derive(Clone, Serialize)]
struct ExternalOutputBrief {
    id: String,
    endpoint_id: String,
    display_name: String,
    #[serde(default = "default_device_kind")]
    kind: String,
    #[serde(default)]
    stream_name: Option<String>,
}

#[allow(dead_code)]
fn default_device_kind() -> String {
    "device".to_owned()
}

/// 引擎状态视图。
#[derive(Clone, Serialize)]
struct EngineStateBrief {
    state: &'static str,
    running: bool,
    failed: bool,
    last_error: Option<String>,
}

/// 引擎统计视图（有界快照，供状态徽标/诊断展示）。
#[derive(Clone, Serialize)]
struct EngineStatsBrief {
    capture_packets: u64,
    captured_frames: u64,
    rendered_frames: u64,
    render_writes: u64,
    fifo_overflows: u64,
    fifo_underflows: u64,
    discontinuities: u64,
    reconnect_attempts: u64,
    captured_peak: f32,
    /// 每条 send 的逐通道（L/R）峰值，键为 send id，值为 `[left, right]`（0.0~1.0）。
    send_peaks: std::collections::HashMap<String, Vec<f32>>,
}

/// 统一服务错误视图（保留分类、endpoint ID、HRESULT 与中文建议）。
#[derive(Clone, Debug, Serialize)]
struct ServiceErrorBrief {
    category: &'static str,
    message: String,
    endpoint_id: Option<String>,
    hresult: Option<i32>,
    hint: Option<String>,
}

/// 前端发起的路由编辑意图。
#[derive(Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum RouteEditRequest {
    AddSource {
        id: String,
        kind: String,
        display_name: String,
        endpoint_id: Option<String>,
        process_id: Option<u32>,
        #[serde(default)]
        executable_path: Option<String>,
        /// VBAN 网络源（kind == "vban"）的接收流名。
        #[serde(default)]
        stream_name: Option<String>,
    },
    RemoveSource {
        id: String,
    },
    AddOutputChannel {
        id: String,
        display_name: String,
    },
    RemoveOutputChannel {
        id: String,
    },
    AddExternalOutput {
        id: String,
        endpoint_id: String,
        display_name: String,
        /// 输出目标类型："device" | "vban"。
        #[serde(default)]
        kind: Option<String>,
        /// VBAN 网络目标（kind == "vban"）的发送流名。
        #[serde(default)]
        stream_name: Option<String>,
        /// VBAN 网络目标（kind == "vban"）的远端地址（ip:port）。
        #[serde(default)]
        remote_addr: Option<String>,
    },
    RemoveExternalOutput {
        id: String,
    },
    AddSend {
        id: String,
        source_id: String,
        output_channel_id: String,
    },
    AddSendToOutput {
        id: String,
        output_channel_id: String,
        external_output_id: String,
    },
    RemoveSend {
        id: String,
    },
    SetSendEnabled {
        id: String,
        enabled: bool,
    },
    SetSendMuted {
        id: String,
        muted: bool,
    },
    SetSendGain {
        id: String,
        gain_db: f32,
    },
    SetSourceName {
        id: String,
        display_name: String,
    },
    SetOutputChannelName {
        id: String,
        display_name: String,
    },
    SetExternalOutputName {
        id: String,
        display_name: String,
    },
    SetSendChannelMap {
        id: String,
        channel_map: Vec<[u16; 2]>,
    },
    ReplaceProcessSourceWithDevice {
        old_source_id: String,
        new_source_id: String,
        endpoint_id: String,
        display_name: String,
    },
}

// ---------------------------------------------------------------------------
// Tauri 托管状态（权威状态已下沉至 app-service::StateHub）
// ---------------------------------------------------------------------------

/// 壳层托管状态类型别名。
///
/// Phase 2 起，权威状态（路由编辑器、引擎服务、应用设置、网络身份、
/// 发现/桥接句柄、state_revision）全部持有在 `app-service::StateHub`；
/// 壳层命令与后台线程只是 StateHub 的投影通道，不再持有独立状态副本。
/// `config_path` 等壳层职责（Tauri 配置目录解析）在 `run()` 中解析后交给
/// `StateHub::new`。
type AppState = StateHub;

/// 解析配置文件路径：`<app_config_dir>/config.json`。
///
/// `app_config_dir` 由 Tauri 按平台返回标准配置目录（如 Windows 的
/// `%APPDATA%/LoopMaster`）。目录不存在时尝试创建，失败则回退到当前目录，
/// 保证命令层始终有可用路径。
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

/// 确保本机网络身份存在：读取配置中的 `network`，缺失 node_id 时生成并持久化。
///
/// 返回当前身份快照（含 network_enabled 与本机 IP 列表）。
fn ensure_node_identity(state: &AppState) -> NodeIdentityBrief {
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
        Err(ConfigError::NotFound(_)) => {
            AppConfig::new(loopmaster_audio_core::RouteGraph::default())
        }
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

fn validate_graph_endpoints(graph: &RouteGraph) -> Result<(), ServiceErrorBrief> {
    let repository = DeviceRepository::new().map_err(service_error_brief)?;
    let devices = repository.list_devices().map_err(service_error_brief)?;

    for source in &graph.sources {
        let expected = match source.kind {
            SourceKind::DeviceCapture => Some(DeviceFlow::Capture),
            SourceKind::DeviceLoopback => Some(DeviceFlow::Render),
            SourceKind::ProcessLoopback => None,
            // VBAN 网络源不依赖真实设备。
            SourceKind::Vban => None,
        };
        if let Some(expected) = expected {
            let endpoint = source.endpoint_id.as_ref().ok_or_else(|| {
                ServiceErrorBrief::invalid_endpoint(
                    None,
                    format!("音源“{}”缺少 endpoint ID", source.display_name),
                )
            })?;
            validate_endpoint(&devices, endpoint, expected, &source.display_name)?;
        }
    }
    for sink in &graph.sinks {
        // VBAN 网络目标不依赖真实渲染设备，跳过 endpoint 校验。
        if sink.kind == SinkKind::Vban {
            continue;
        }
        validate_endpoint(
            &devices,
            &sink.endpoint_id,
            DeviceFlow::Render,
            &sink.display_name,
        )?;
    }
    Ok(())
}

fn validate_endpoint(
    devices: &[DeviceModel],
    endpoint: &EndpointId,
    expected: DeviceFlow,
    display_name: &str,
) -> Result<(), ServiceErrorBrief> {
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
    Ok(())
}

fn forward_event(app: &tauri::AppHandle, event: ServiceEvent) {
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
// 只读命令
// ---------------------------------------------------------------------------

/// 返回当前应用版本号（来自 Cargo.toml，与 tauri.conf.json 保持一致）。
#[tauri::command]
fn get_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// 检查更新结果。
#[derive(serde::Serialize)]
struct LatestRelease {
    /// 最新版本标签（如 "v1.2.1"）。
    latest: String,
    /// 对应的 Releases 页面地址（供浏览器打开下载）。
    page: String,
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

/// 通过 Releases 页 302 跳转探测最新版本。
///
/// 故意不走 GitHub API：未认证限额每 IP 每小时 60 次，走代理的共享出口 IP
/// 几乎必然超限（403）。Releases 页跳转目标是同站 URL，跟随重定向后
/// 从最终地址解析出标签即可，无限额。
/// 网络阻塞调用放到 `spawn_blocking` 并配置连接/总超时，避免卡住 Tauri 异步调度器。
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

/// 返回本机网络身份（node_id/device_name/network_enabled/web_port）。
#[tauri::command]
fn get_node_identity(state: tauri::State<'_, Arc<AppState>>) -> NodeIdentityBrief {
    ensure_node_identity(&state)
}

/// 抑制子进程控制台窗口闪现（netsh/powershell 是控制台程序，不加会闪黑框）。
fn suppress_child_console(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
}

/// 查询某条入站放行规则是否存在。
///
/// `netsh show rule` 无需提权；`None` 表示查询本身执行失败（平台不支持或
/// netsh 不可用），与"规则不存在"（`Some(false)`）区分开。
fn firewall_rule_exists(name: &str) -> Option<bool> {
    let mut cmd = std::process::Command::new("netsh");
    cmd.args([
        "advfirewall",
        "firewall",
        "show",
        "rule",
        &format!("name={name}"),
    ]);
    suppress_child_console(&mut cmd);
    let output = cmd.output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    Some(text.contains(name))
}

/// 构造手动放行命令（纯 CMD/netsh 兼容命令，UAC 不可用或自动放行失败时给用户复制执行）。
fn manual_firewall_commands(web_port: u16) -> String {
    let webrtc = webrtc_udp_rule_command_raw().unwrap_or_default();
    format!(
        "netsh advfirewall firewall add rule name=\"{FW_RULE_VBAN_UDP}\" dir=in action=allow protocol=UDP localport={VBAN_SERVICE_PORT} profile=any remoteip=localsubnet && netsh advfirewall firewall add rule name=\"{FW_RULE_WEB_TCP}\" dir=in action=allow protocol=TCP localport={web_port} profile=any remoteip=localsubnet{}",
        if webrtc.is_empty() {
            String::new()
        } else {
            format!(" && {webrtc}")
        }
    )
}

/// 组装检测结果（引导文案按两条规则各自状态生成）。
fn firewall_result(
    web_port: u16,
    port_available: bool,
    vban_rule_exists: bool,
    web_rule_exists: bool,
    webrtc_rule_exists: bool,
    checked: bool,
) -> FirewallCheckResult {
    let rule_exists = vban_rule_exists && web_rule_exists && webrtc_rule_exists;
    let message = if !checked {
        "当前平台未检查防火墙规则。".to_owned()
    } else if rule_exists && port_available {
        format!(
            "防火墙已放行：UDP {VBAN_SERVICE_PORT}（VBAN）、TCP {web_port}（Web 控制台）与监听媒体（WebRTC UDP）。"
        )
    } else if vban_rule_exists && web_rule_exists && !webrtc_rule_exists {
        format!(
            "VBAN 与 Web 控制台已放行，但网页端监听的 WebRTC UDP 未放行（手机监听会无声）。请点「一键放行」或在管理员终端运行：{}",
            webrtc_udp_rule_command_raw().unwrap_or_default()
        )
    } else if rule_exists {
        format!("防火墙规则已存在，但 UDP {VBAN_SERVICE_PORT} 端口当前被占用。")
    } else {
        let mut missing = Vec::new();
        if !vban_rule_exists {
            missing.push(format!("UDP {VBAN_SERVICE_PORT}（VBAN 音频）"));
        }
        if !web_rule_exists {
            missing.push(format!("TCP {web_port}（Web 控制台）"));
        }
        if !webrtc_rule_exists {
            missing.push("UDP（网页端监听/WebRTC，程序级放行）".to_owned());
        }
        format!(
            "尚未放行：{}。请在管理员终端运行：{}",
            missing.join("、"),
            manual_firewall_commands(web_port)
        )
    };

    FirewallCheckResult {
        port_available,
        rule_exists,
        vban_rule_exists,
        web_rule_exists,
        webrtc_rule_exists,
        checked,
        message,
    }
}

/// 检测网络功能所需的 Windows 防火墙放行情况（VBAN UDP + Web 控制台 TCP）。
#[tauri::command]
fn check_network_firewall(state: tauri::State<'_, Arc<AppState>>) -> FirewallCheckResult {
    let web_port = {
        let port = state.identity().web_port;
        if port == 0 {
            DEFAULT_WEB_PORT
        } else {
            port
        }
    };
    // 1) 端口可绑定检测：尝试绑定 0.0.0.0:6980，成功表示空闲可用。
    let port_available =
        state.bridge().is_some() || std::net::UdpSocket::bind("0.0.0.0:6980").is_ok();

    // 2) 逐条查询规则：仅 Windows 支持；任一条查询执行失败即标记未检查。
    let (vban_rule_exists, web_rule_exists, webrtc_rule_exists, checked) = if cfg!(windows) {
        match (
            firewall_rule_exists(FW_RULE_VBAN_UDP),
            firewall_rule_exists(FW_RULE_WEB_TCP),
            firewall_rule_exists(FW_RULE_WEBRTC_UDP),
        ) {
            (Some(vban), Some(web), Some(webrtc)) => (vban, web, webrtc, true),
            _ => (false, false, false, false),
        }
    } else {
        (false, false, false, false)
    };

    firewall_result(
        web_port,
        port_available,
        vban_rule_exists,
        web_rule_exists,
        webrtc_rule_exists,
        checked,
    )
}

/// 自动放行 VBAN（UDP）与 Web 控制台（TCP）入站防火墙（提权执行 netsh）。
///
/// 行为约定（历史教训：规则名含空格会被 netsh 截断，检查永远匹配不到，
/// 每次都重复弹 UAC 并堆积同名规则）：
/// - **幂等**：两条规则都存在时直接返回，**不再触发 UAC**；
/// - **只补缺失**：只为缺失的规则生成 netsh 命令，一次提权完成；
/// - **清理历史**：顺带删除被截断产生的遗留规则 `LoopMaster`；
/// - **逐条校验**：执行后重新查询每条规则，缺哪条报哪条（返回 `Err`），
///   并在错误信息里给出可复制的手动命令。
#[tauri::command]
fn enable_network_firewall(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<FirewallCheckResult, String> {
    let web_port = {
        let port = state.identity().web_port;
        if port == 0 {
            DEFAULT_WEB_PORT
        } else {
            port
        }
    };
    let port_available =
        state.bridge().is_some() || std::net::UdpSocket::bind("0.0.0.0:6980").is_ok();

    let vban_rule_exists = firewall_rule_exists(FW_RULE_VBAN_UDP).unwrap_or(false);
    let web_rule_exists = firewall_rule_exists(FW_RULE_WEB_TCP).unwrap_or(false);
    let webrtc_rule_exists = firewall_rule_exists(FW_RULE_WEBRTC_UDP).unwrap_or(false);
    let legacy_exists = firewall_rule_exists(FW_RULE_LEGACY).unwrap_or(false);
    // 无需任何改动（三条规则都在且无遗留）时直接返回，**不触发 UAC**；
    // 存在遗留规则时仍走一次提权清理（清理完成后即永久免提权）。
    if vban_rule_exists && web_rule_exists && webrtc_rule_exists && !legacy_exists {
        log_line("enable_network_firewall: 三条规则均已存在且无遗留，跳过提权");
        return Ok(firewall_result(
            web_port,
            port_available,
            true,
            true,
            true,
            true,
        ));
    }

    // 提权脚本：一个 UAC 内完成清理 + 补缺失规则（netsh 命令写进临时 ps1，
    // 避免多层引号转义出错）。
    let mut lines: Vec<String> = Vec::new();
    if legacy_exists {
        log_line("enable_network_firewall: 清理遗留规则 LoopMaster");
        lines.push(format!(
            "netsh advfirewall firewall delete rule name=\"{FW_RULE_LEGACY}\" | Out-Null"
        ));
    }
    if !vban_rule_exists {
        lines.push(format!(
            "netsh advfirewall firewall add rule name=\"{FW_RULE_VBAN_UDP}\" dir=in action=allow protocol=UDP localport={VBAN_SERVICE_PORT} profile=any remoteip=localsubnet | Out-Null"
        ));
    }
    if !web_rule_exists {
        lines.push(format!(
            "netsh advfirewall firewall add rule name=\"{FW_RULE_WEB_TCP}\" dir=in action=allow protocol=TCP localport={web_port} profile=any remoteip=localsubnet | Out-Null"
        ));
    }
    if !webrtc_rule_exists {
        match webrtc_udp_rule_ps_command() {
            Some(cmd) => lines.push(cmd),
            None => {
                log_line("enable_network_firewall: 无法定位当前可执行文件，跳过 WebRTC UDP 规则")
            }
        }
    }
    lines.push("exit $LASTEXITCODE".to_owned());

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let script_path = std::env::temp_dir().join(format!(
        "loopmaster-firewall-allow-{}-{stamp}.ps1",
        std::process::id()
    ));
    std::fs::write(&script_path, lines.join("\r\n"))
        .map_err(|e| format!("写入放行脚本失败: {e}"))?;
    let escaped_script = ps_single_quote_escape(&script_path.display().to_string());
    let command = format!(
        "$p = Start-Process -FilePath 'powershell' -ArgumentList '-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File','{escaped_script}' -Verb RunAs -WindowStyle Hidden -Wait -PassThru; exit $p.ExitCode"
    );
    log_line(&format!(
        "enable_network_firewall: 提权放行（vban={vban_rule_exists} web={web_rule_exists} legacy={legacy_exists}）"
    ));
    let mut cmd = std::process::Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", &command]);
    suppress_child_console(&mut cmd);
    let status = cmd.status().map_err(|e| format!("触发放行失败: {e}"))?;
    let _ = std::fs::remove_file(&script_path);

    if !status.success() {
        return Err(format!(
            "未获得管理员授权或 netsh 执行失败，防火墙未放行。可在管理员终端手动执行：{}",
            manual_firewall_commands(web_port)
        ));
    }

    // 逐条复核：UAC 通过但规则仍缺失时不再静默成功。
    let vban_rule_exists = firewall_rule_exists(FW_RULE_VBAN_UDP).unwrap_or(false);
    let web_rule_exists = firewall_rule_exists(FW_RULE_WEB_TCP).unwrap_or(false);
    let webrtc_rule_exists = firewall_rule_exists(FW_RULE_WEBRTC_UDP).unwrap_or(false);
    if !vban_rule_exists || !web_rule_exists || !webrtc_rule_exists {
        let mut missing = Vec::new();
        if !vban_rule_exists {
            missing.push(format!("UDP {VBAN_SERVICE_PORT}（{FW_RULE_VBAN_UDP}）"));
        }
        if !web_rule_exists {
            missing.push(format!("TCP {web_port}（{FW_RULE_WEB_TCP}）"));
        }
        if !webrtc_rule_exists {
            missing.push(format!("UDP（{FW_RULE_WEBRTC_UDP}）"));
        }
        return Err(format!(
            "防火墙规则校验失败，仍缺少：{}。请手动执行：{}",
            missing.join("、"),
            manual_firewall_commands(web_port)
        ));
    }

    log_line("enable_network_firewall: 三条规则均已放行");
    Ok(firewall_result(
        web_port,
        port_available,
        vban_rule_exists,
        web_rule_exists,
        webrtc_rule_exists,
        true,
    ))
}

/// 返回当前局域网发现的 VBAN 节点列表快照。
#[tauri::command]
fn get_network_nodes(state: tauri::State<'_, Arc<AppState>>) -> Vec<NetworkNodeBrief> {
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

/// 手动添加一个 VBAN 网络节点（mDNS 不可用时的回退路径，见专项文档 6.4）。
///
/// 手动节点不经过 mDNS 发现，直接由用户指定 IP/端口/流名；返回的节点概要
/// 与自动发现节点类型一致，前端将其加入可选列表供路由选择使用。
#[tauri::command]
fn add_manual_vban_node(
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
    // 校验地址（支持 IPv4 字面量；主机名解析交给后续连接阶段）。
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
        // 手动节点用"地址:端口/流名"合成稳定 ID，避免与 mDNS node_id 冲突。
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
///
/// 开启：发布本机 VBAN 服务（Advertiser）+ 确保 Browser 监听。
/// 关闭：下架本机服务（Browser 仍持续监听，便于发现其他电脑）。
/// 返回更新后的本机身份（含新 `network_enabled`）。
#[tauri::command]
fn set_network_enabled(
    enabled: bool,
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<NodeIdentityBrief, ServiceErrorBrief> {
    log_line(&format!("set_network_enabled: 进入 enabled={enabled}"));
    // 关闭网络功能：下架本机 mDNS 服务 + 停止 VBAN 桥接 + 停止内嵌 Web 控制台
    // （不再收发网络音频、不再监听局域网 HTTPS）。均异步化/不 join，不卡 UI。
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
    // 持久化 network_enabled 到配置；失败时若刚开启则回滚下架。
    log_line("set_network_enabled: 步骤4 读取配置准备持久化");
    let mut config = match AppConfig::load_from(state.config_path()) {
        Ok(config) => config,
        Err(ConfigError::NotFound(_)) => {
            AppConfig::new(loopmaster_audio_core::RouteGraph::default())
        }
        Err(e) => {
            log_line(&format!("set_network_enabled: 配置读取失败 {e}"));
            if enabled {
                stop_advertising(&state); // 回滚已发布的 Advertiser
            }
            return Err(config_error_brief(e));
        }
    };
    config.network.network_enabled = enabled;
    if let Err(e) = config.save_to(state.config_path()) {
        log_line(&format!("set_network_enabled: 配置保存失败 {e}"));
        if enabled {
            stop_advertising(&state); // 回滚已发布的 Advertiser
        }
        return Err(config_error_brief(e));
    }
    log_line("set_network_enabled: 步骤5 配置已持久化");
    // 用缓存的身份 + 新的开关状态构造返回值，避免依赖 ensure_node_identity
    // 的缓存短路导致返回旧 network_enabled。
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
    // 开启网络功能时一并启动内嵌 Web 控制台（端口默认 8920）；启动失败不
    // 阻断 VBAN/mDNS 主流程，仅记录诊断日志。
    if enabled {
        if let Err(error) = start_web_console(&state) {
            log_line(&format!(
                "set_network_enabled: Web 控制台启动失败: {error:?}"
            ));
        } else {
            // 首次开启时 web_port 可能由 0 补齐为默认 8920，同步回返回值。
            brief.web_port = state.identity().web_port;
        }
    }
    // 开启网络功能：VBAN 桥接的 FIFO 是引擎 session 的一部分，关闭开关时桥接
    // 已把旧 FIFO 释放；重新开启必须让 supervisor 重建 session 并生成新 FIFO。
    // 因此：若引擎正在运行，则重启引擎（stop → start），start_engine 命令里会
    // 重新 spawn_network_bridge 并拿到新句柄。绝不能在这里直接 spawn 等句柄
    // （supervisor 只在 start 时 send 一次，重复 recv 会永久阻塞导致卡死/崩溃）。
    if enabled {
        log_line("set_network_enabled: 步骤7 检查引擎是否需重启以重建桥接");
        let running = {
            let engine = state.engine();
            engine
                .as_ref()
                .map(|e| e.status().state == loopmaster_audio_windows::AudioEngineState::Running)
                .unwrap_or(false)
        };
        if running {
            log_line("set_network_enabled: 步骤8 引擎运行中，重启以重建 VBAN 桥接");
            let bridge_state = state.inner().clone();
            // 在后台线程重启引擎，避免阻塞 UI 命令线程；持 route_operation 锁与路由编辑/启停串行化。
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
                            if let Err(err) = e.command(loopmaster_app_service::EngineCommand::Stop)
                            {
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
                            Some(e) => {
                                match e.command(loopmaster_app_service::EngineCommand::Start) {
                                    Ok(()) => true,
                                    Err(err) => {
                                        log_line(&format!(
                                            "set_network_enabled: 后台重启引擎失败: {err}"
                                        ));
                                        false
                                    }
                                }
                            }
                            None => false,
                        }
                    };
                    bridge_state.bump();
                    let should_spawn = start_ok && bridge_state.identity().network_enabled;
                    drop(_op);
                    if should_spawn {
                        // Start 后 supervisor 会重建 session 并 send 新句柄，
                        // 此时才 spawn bridge 等待句柄。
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

// ---------------------------------------------------------------------------
// 引擎控制命令
// ---------------------------------------------------------------------------

/// 启动引擎。每次启动都使用当前编辑器暂存路由重建 EngineService 并启动，
/// 以保证引擎图与编辑器一致；`update_graph` 依赖运行中的 supervisor 写入
/// `graph_tx`，但 supervisor 仅在 `Start` 后建立 `graph_tx`，因此不能在
/// `Start` 之前调用 `ApplyRoute`（否则会收到 `AudioEngineError::NotRunning`）。
///
/// 旧实例若存在则先 stop 并丢弃，避免两次启动间图不一致。
#[tauri::command]
fn start_engine(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<(), ServiceErrorBrief> {
    log_line("start_engine: 收到启动引擎命令");
    let _operation = state.route_operation();
    {
        let editor = state.editor();
        validate_graph_endpoints(editor.draft())?;
    }
    // 1) 若已有引擎实例，先停止并丢弃（含其网络桥接），确保用最新图重建。
    stop_network_bridge(&state);
    if let Some(old) = state.take_engine() {
        let _ = old.command(EngineCommand::Stop);
    }
    // 2) 用当前编辑器草图创建 EngineService 并启动。
    ensure_engine(&app, &state).map_err(service_error_brief)?;
    let engine_slot = state.engine();
    let engine = engine_slot.as_ref().expect("引擎已创建");
    engine
        .command(EngineCommand::Start)
        .map_err(service_error_brief)?;
    drop(engine_slot);
    state.bump();
    // 3) 启动后异步轮询网络句柄，就绪后建立 VBAN 桥接。
    let bridge_state = state.inner().clone();
    spawn_network_bridge(app, bridge_state);
    Ok(())
}

/// 停止引擎。引擎尚未创建时返回错误。
#[tauri::command]
fn stop_engine(state: tauri::State<'_, Arc<AppState>>) -> Result<(), ServiceErrorBrief> {
    // 停止网络桥接（其句柄依赖当前引擎 session）。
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
    // 重连重建了引擎 session（新网络 FIFO），需重新建立网络桥接。
    stop_network_bridge(&state);
    let bridge_state = state.inner().clone();
    spawn_network_bridge(app, bridge_state);
    Ok(())
}

/// 应用一次路由编辑（写入暂存图并校验）。拓扑变化需重启会在
/// `apply_route_edit` 的返回值或后续状态中体现，前端不得静默丢弃修改。
///
/// send 级热更新（`SetSendEnabled`/`SetSendMuted`/`SetSendGain`）除写入草稿外，
/// 若引擎正在运行还会转发为 `EngineCommand` 立即生效；非运行态仅更新草稿，
/// 下次 `start_engine` 基于草稿重建引擎时生效。
#[tauri::command]
fn apply_route_edit(
    state: tauri::State<'_, Arc<AppState>>,
    request: RouteEditRequest,
) -> Result<(), ServiceErrorBrief> {
    let _operation = state.route_operation();
    let mut next_editor = state.editor().clone();
    apply_request_to_editor(&mut next_editor, &request)?;

    // 运行中先更新引擎；失败则不替换草稿，保证两者仍指向同一版本。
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
            validate_endpoint(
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
                display_name,
            )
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
            validate_endpoint(
                &devices,
                &EndpointId(endpoint_id.clone()),
                expected,
                display_name,
            )?;
            let edit = request_to_route_edit(request.clone()).map_err(ServiceErrorBrief::graph)?;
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
    source.display_name = display_name.to_owned();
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
///
/// 仅对 `Running` 引擎执行热更新；引擎未创建或未运行时不转发（草稿已在
/// `apply_route_edit` 步骤 1 更新，下次 `start_engine` 会基于草稿重建引擎并生效）。
///
/// 注意：`SetSendChannelMap` 暂无对应的 `EngineCommand` 热更新变体，故走整图
/// 替换路径（重启生效），此处不转发。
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
        _ => None,
    };
    let command = match command {
        Some(c) => c,
        None => return Ok(()),
    };
    let engine_slot = state.engine();
    let engine = match engine_slot.as_ref() {
        Some(e) => e,
        None => return Ok(()), // 引擎尚未创建
    };
    if engine.status().state != AudioEngineState::Running {
        return Ok(()); // 未运行：草稿已更新，下次启动生效
    }
    engine.command(command).map_err(service_error_brief)?;
    drop(engine_slot);
    // 不在此处提前 bump：调用方 apply_route_edit 会在 replace_editor 后统一 bump，
    // 避免订阅者提前收到携带旧草稿的快照。
    Ok(())
}

// ---------------------------------------------------------------------------
// 配置持久化命令（阶段 D：自动保存当前路由，启动加载上次配置）
// ---------------------------------------------------------------------------

/// 把当前编辑器草稿保存为配置文件（原子写入）。
///
/// 保存的是**草稿图**（`RouteEditor.draft()`），即当前 UI 展示的拓扑，与引擎
/// 是否运行无关；引擎运行中的热更新也已同步进草稿，故保存即反映最新状态。
#[tauri::command]
fn save_config(state: tauri::State<'_, Arc<AppState>>) -> Result<(), ServiceErrorBrief> {
    persist_config(&state)
}

/// 把当前编辑器草稿 + 运行期设置 + 网络配置写入配置文件（原子写入）。
/// 供 `save_config` 命令与后台进程监控线程复用。
fn persist_config(state: &AppState) -> Result<(), ServiceErrorBrief> {
    let mut config = AppConfig::new(state.route_snapshot());
    // 保留运行期设置，避免路由保存把设置字段重置为默认。
    let settings = state.settings().clone();
    config.ui_state.theme = settings.theme;
    config.ui_state.start_on_boot = settings.start_on_boot;
    config.ui_state.launch_hidden = settings.launch_hidden;

    // 保留磁盘已有 network 配置并以运行期权威身份/配对开关覆盖，
    // 避免任意路由编辑或进程重绑后抹掉 node_id、network_enabled、web_port 与 require_pairing。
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

/// 启动局域网节点监听（Browser），并把节点上线/下线事件转发为 Tauri event。
///
/// 已在运行则无操作；线程退出（daemon 停止）时清空槽位以便再次启动。
/// Browser 独立于本机服务发布（Advertiser）持续运行，便于随时发现其他电脑。
fn start_browser(app: tauri::AppHandle, state: &AppState) {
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
    // 事件转发线程：把上线/下线事件 emit 给前端。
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
fn start_advertising(app: tauri::AppHandle, state: &AppState) -> Result<(), ServiceErrorBrief> {
    // 确保 Browser 在监听。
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

/// 下架本机 VBAN 服务（关闭网络功能）。
///
/// mDNS daemon 的关闭（unregister + shutdown）可能耗时数秒，直接在 UI/命令线程
/// drop 会**卡死界面**（实测关闭网络开关时卡死的主因）。因此只把 advertiser 取出，
/// 真正的关闭放到后台线程执行，本函数立即返回。
fn stop_advertising(state: &AppState) {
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
                drop(advertiser); // 后台线程执行 unregister + daemon.shutdown
                log_line("stop_advertising: mDNS 服务已关闭");
            })
            .expect("创建 mDNS 关闭线程失败");
    }
}

/// 停止 VBAN 网络桥接（幂等）。
///
/// 桥接线程收到 stop 后自行退出（NetworkBridge::shutdown 不 join），此处只是
/// 取出并释放句柄，UI 立即返回，不会卡死。
fn stop_network_bridge(state: &AppState) {
    // StateHub::take_bridge_recovering 内部处理锁中毒（不 panic，取中毒内部数据）。
    if let Some(bridge) = state.take_bridge_recovering() {
        drop(bridge); // Drop → shutdown：置 stop + detach，不 join
    }
}

/// 启动内嵌 Web 控制台（幂等）。
///
/// `web_port` 为 0（旧配置缺省）时取默认端口 8920 并持久化，随后生成/恢复
/// TLS 材料并绑定 HTTPS。启动失败返回错误，由调用方决定是否阻断。
fn start_web_console(state: &Arc<AppState>) -> Result<(), ServiceErrorBrief> {
    if state.web().is_some() {
        return Ok(());
    }
    let mut port = state.identity().web_port;
    if port == 0 {
        port = DEFAULT_WEB_PORT;
        let mut config = match AppConfig::load_from(state.config_path()) {
            Ok(config) => config,
            Err(ConfigError::NotFound(_)) => {
                AppConfig::new(loopmaster_audio_core::RouteGraph::default())
            }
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
        tls: false, // 产品决策 2026-08-31：浏览器控制台默认 HTTP，直接打开无需证书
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

/// 查询本机根证书信任状态（只读）。
#[tauri::command]
fn get_local_ca_status(state: tauri::State<'_, Arc<AppState>>) -> CaTrustStatus {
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

/// 把本机根证书安装到当前用户的受信任根证书存储（无需管理员）。
///
/// 安装后 Chrome / Edge 访问 `https://<本机IP>:<端口>` 不再有证书告警。
/// Firefox 不读 Windows 证书存储，需自行导入或开启
/// `security.enterprise_roots.enabled`。
#[tauri::command]
fn install_local_ca(state: tauri::State<'_, Arc<AppState>>) -> Result<CaTrustStatus, String> {
    let dir = loopmaster_app_service::web_server::tls_dir_for(state.config_path())
        .ok_or_else(|| "配置目录无效，无法定位根证书。".to_owned())?;
    loopmaster_app_service::web_server::tls::install_local_ca(&dir).map_err(|e| e.to_string())
}

/// 从当前用户的受信任根证书存储中移除 LoopMaster 根证书。
#[tauri::command]
fn remove_local_ca(state: tauri::State<'_, Arc<AppState>>) -> Result<CaTrustStatus, String> {
    let dir = loopmaster_app_service::web_server::tls_dir_for(state.config_path())
        .ok_or_else(|| "配置目录无效，无法定位根证书。".to_owned())?;
    loopmaster_app_service::web_server::tls::remove_local_ca(&dir).map_err(|e| e.to_string())
}

/// 开启配对窗口（5 分钟，候选），返回 secret/PIN 供桌面渲染二维码。
#[tauri::command]
fn start_pairing(state: tauri::State<'_, Arc<AppState>>) -> PairingInfo {
    state.auth().start_pairing()
}

/// 关闭配对窗口。
#[tauri::command]
fn stop_pairing(state: tauri::State<'_, Arc<AppState>>) {
    state.auth().stop_pairing();
}

/// 当前配对窗口状态（未开启/已过期返回 None）。
#[tauri::command]
fn get_pairing_status(state: tauri::State<'_, Arc<AppState>>) -> Option<PairingInfo> {
    state.auth().pairing_status()
}

/// 已信任设备列表（用于"忘记设备 / 重置全部"）。
#[tauri::command]
fn list_trusted_devices(state: tauri::State<'_, Arc<AppState>>) -> Vec<DeviceSummary> {
    state.auth().list_devices()
}

/// 忘记单个可信设备（立即关闭其 /ws 连接）。
#[tauri::command]
fn forget_device(state: tauri::State<'_, Arc<AppState>>, device_id: String) -> Result<(), String> {
    state
        .auth()
        .forget(&device_id)
        .map_err(|error| error.to_string())
}

/// 重置全部局域网信任。
#[tauri::command]
fn reset_trust(state: tauri::State<'_, Arc<AppState>>) -> Result<(), String> {
    state.auth().reset().map_err(|error| error.to_string())
}

/// 是否要求配对才能访问控制台（默认关闭：局域网内设备直接访问）。
#[tauri::command]
fn get_pairing_required(state: tauri::State<'_, Arc<AppState>>) -> bool {
    state.require_pairing()
}

/// 切换"要求配对"：动态生效（/ws 实时校验）并持久化到配置。
#[tauri::command]
fn set_pairing_required(
    state: tauri::State<'_, Arc<AppState>>,
    enabled: bool,
) -> Result<(), String> {
    state
        .set_require_pairing(enabled)
        .map_err(|error| error.to_string())
}

/// 停止内嵌 Web 控制台（幂等；优雅关闭放后台线程，不阻塞 UI）。
fn stop_web_console(state: &AppState) {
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

/// 异步建立 VBAN 网络桥接：引擎 Start 后 supervisor 后台创建 session 并发送
/// 网络句柄，需轮询 `take_network_handles()` 直至就绪。
/// 日志文件路径（`%LOCALAPPDATA%\com.loopmaster.app\loopmaster.log`）。
fn log_file_path() -> Option<std::path::PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|dir| {
        std::path::PathBuf::from(dir)
            .join("com.loopmaster.app")
            .join("loopmaster.log")
    })
}

/// 追加一行诊断日志到日志文件（release build 的 stderr 在 Windows GUI 下会被丢弃，
/// 因此用文件日志排查网络桥接等后台问题）。失败时静默（不影响主流程）。
fn log_line(message: &str) {
    let Some(path) = log_file_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let line = format!(
        "[{}] {message}\n",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    );
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        use std::io::Write;
        let _ = file.write_all(line.as_bytes());
    }
    // 同时输出到 stderr，便于调试构建查看。
    eprintln!("[loopmaster] {message}");
}

fn spawn_network_bridge(app: tauri::AppHandle, state: Arc<AppState>) {
    // 网络功能总开关：关闭时完全不参与网络通信（不收发 VBAN 音频），
    // 避免"用户关了开关但 Vban 节点仍在收发"的行为不一致。
    let network_enabled = {
        let cached = state.identity();
        if !cached.node_id.is_empty() {
            cached.network_enabled
        } else {
            drop(cached);
            match AppConfig::load_from(state.config_path()) {
                Ok(config) => config.network.network_enabled,
                Err(_) => false,
            }
        }
    };
    if !network_enabled {
        log_line("spawn_network_bridge: 网络功能已关闭，不启动桥接（不收发 VBAN）");
        return;
    }
    // 路由图中若无 VBAN 源/目标，无需桥接。
    // 先查内存中的编辑器草稿；若草稿未包含 VBAN 节点（例如进程重启后尚未
    // 把配置载入编辑器），回退到持久化配置里的路由图，避免"配置里有 VBAN
    // 节点但桥接不启动"导致 6980 永不监听。
    // 详细记录草稿与配置里的 VBAN 节点，便于诊断"为什么桥接没启动"。
    let draft_vban: Vec<String> = {
        let editor = state.editor();
        let draft = editor.draft();
        let mut names = Vec::new();
        for s in &draft.sources {
            if s.kind == SourceKind::Vban {
                names.push(format!("source:{}", s.display_name));
            }
        }
        for s in &draft.sinks {
            if s.kind == SinkKind::Vban {
                names.push(format!(
                    "sink:{} remote={:?} stream={:?}",
                    s.display_name, s.remote_addr, s.stream_name
                ));
            }
        }
        names
    };
    let config_vban: Vec<String> = match AppConfig::load_from(state.config_path()) {
        Ok(config) => {
            let mut names = Vec::new();
            for s in &config.graph.sources {
                if s.kind == SourceKind::Vban {
                    names.push(format!("source:{}", s.display_name));
                }
            }
            for s in &config.graph.sinks {
                if s.kind == SinkKind::Vban {
                    names.push(format!(
                        "sink:{} remote={:?} stream={:?}",
                        s.display_name, s.remote_addr, s.stream_name
                    ));
                }
            }
            names
        }
        Err(e) => vec![format!("配置读取失败: {e}")],
    };
    log_line(&format!(
        "spawn_network_bridge: 草稿 VBAN 节点={:?} 配置 VBAN 节点={:?}",
        draft_vban, config_vban
    ));

    let has_vban = !draft_vban.is_empty()
        || config_vban
            .iter()
            .any(|n| n.starts_with("source:") || n.starts_with("sink:"));
    if !has_vban {
        log_line("spawn_network_bridge: 无 VBAN 节点，不启动桥接");
        return;
    }
    log_line("spawn_network_bridge: 检测到 VBAN 节点，启动桥接等待线程");
    let handle = app.clone();
    std::thread::Builder::new()
        .name("loopmaster-bridge-wait".into())
        .spawn(move || {
            // 非阻塞短持锁轮询 supervisor 发送的 NetworkIoHandles（最多等待 10 秒）。
            // 严禁在持有 state.engine() 互斥锁期间调用阻塞 recv()，否则一旦引擎未启动或
            // 无句柄产出将永久锁死全部引擎命令与界面状态轮询。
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
            // 构造桥接用的路由图：优先用编辑器草稿；若草稿不含 VBAN 节点
            // （进程重启后配置未载入编辑器），改用持久化配置里的路由图。
            let graph = {
                let editor = state.editor();
                let draft = editor.draft().clone();
                let draft_has_vban = draft.sources.iter().any(|s| s.kind == SourceKind::Vban)
                    || draft.sinks.iter().any(|s| s.kind == SinkKind::Vban);
                if draft_has_vban {
                    log_line("bridge-wait: 使用编辑器草稿作为桥接路由图");
                    draft
                } else {
                    drop(editor);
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

/// 进程声源自动重连：定期枚举当前音频进程，对失效的 ProcessLoopback
/// 声源按可执行路径重新匹配新 PID，更新编辑图并持久化，向前端 emit
/// `process-restored`。PID 未失效或无可执行路径时保持不动。
fn spawn_process_watcher(app: tauri::AppHandle, state: Arc<AppState>) {
    std::thread::Builder::new()
        .name("loopmaster-process-watcher".into())
        .spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(2));
                // 枚举当前有音频会话的进程
                let processes =
                    match ProcessRepository::new().and_then(|repo| repo.list_audio_processes()) {
                        Ok(list) => list,
                        Err(_) => continue,
                    };
                // 持 route_operation 锁读取并更新草稿，避免与 apply_route_edit/start_engine 竞态；
                // 同时跟踪已绑定的活跃 PID，防止多进程应用（如 Chrome/Discord）重复绑到同一 PID。
                let mut restored_events: Vec<(String, u32)> = Vec::new();
                {
                    let _op = state.route_operation();
                    let mut used_pids: std::collections::HashSet<u32> =
                        std::collections::HashSet::new();
                    let stale: Vec<(SourceId, String, u32)> = {
                        let editor = state.editor();
                        let mut stale_list = Vec::new();
                        for s in &editor.draft().sources {
                            if s.kind != SourceKind::ProcessLoopback {
                                continue;
                            }
                            let Some(pid) = s.process_id else {
                                continue;
                            };
                            let alive = processes.iter().any(|p| p.pid == pid);
                            if alive {
                                used_pids.insert(pid);
                            } else if let Some(path) = s.executable_path.clone() {
                                stale_list.push((s.id.clone(), path, pid));
                            }
                        }
                        stale_list
                    };
                    for (source_id, path, old_pid) in stale {
                        // 同一可执行路径下优先找未被其他声源占用的新 PID
                        let new_pid = processes
                            .iter()
                            .find(|p| {
                                p.executable_path.as_deref() == Some(path.as_str())
                                    && p.pid != old_pid
                                    && !used_pids.contains(&p.pid)
                            })
                            .map(|p| p.pid);
                        let Some(new_pid) = new_pid else {
                            continue;
                        };
                        let applied = {
                            state.editor().apply(RouteEdit::SetSourceProcessId {
                                source_id: source_id.clone(),
                                process_id: Some(new_pid),
                            })
                        };
                        if applied.is_err() {
                            continue;
                        }
                        used_pids.insert(new_pid);
                        state.bump();
                        let _ = persist_config(&state);
                        restored_events.push((source_id.0, new_pid));
                    }
                }
                for (source_id, new_pid) in restored_events {
                    let _ = app.emit(
                        "process-restored",
                        serde_json::json!({
                            "source_id": source_id,
                            "process_id": new_pid,
                        }),
                    );
                }
            }
        })
        .expect("创建进程监控线程失败");
}

/// 从配置文件加载路由，替换当前编辑器草稿。
///
/// 文件不存在（`ConfigError::NotFound`）时返回 `Ok(false)`，表示无需加载，
/// 交由前端决定是否建立默认拓扑；其余错误（损坏/版本不支持/校验失败）返回
/// `Err` 以便前端提示。加载成功后标记缺失设备，后续 UI 按 endpoint 可用性
/// 决定是否自动启动引擎。
#[tauri::command]
fn load_config(state: tauri::State<'_, Arc<AppState>>) -> Result<bool, ServiceErrorBrief> {
    let config = match AppConfig::load_from(state.config_path()) {
        Ok(config) => config,
        Err(ConfigError::NotFound(_)) => return Ok(false),
        Err(e) => return Err(config_error_brief(e)),
    };
    state.replace_editor(RouteEditor::new(config.graph));
    Ok(true)
}

/// 读取当前应用设置。
#[tauri::command]
fn get_settings(state: tauri::State<'_, Arc<AppState>>) -> AppSettings {
    state.settings().clone()
}

/// 更新应用设置并持久化到配置文件。
///
/// `theme` 为 `"light"` / `"dark"`，非法值回退为 `"light"`。更新成功后写盘
/// 保留现有路由图，并同步到运行期设置缓存。
#[tauri::command]
fn update_settings(
    theme: Option<String>,
    start_on_boot: Option<bool>,
    launch_hidden: Option<bool>,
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
    if let Some(v) = start_on_boot {
        if v != previous.start_on_boot {
            set_autostart(&app, v)?;
        }
        settings.start_on_boot = v;
    }
    if let Some(v) = launch_hidden {
        settings.launch_hidden = v;
    }
    if let Err(error) = settings.save_to_config(state.config_path()) {
        if settings.start_on_boot != previous.start_on_boot {
            let _ = set_autostart(&app, previous.start_on_boot);
        }
        return Err(config_error_brief(error));
    }
    state.store_settings(settings.clone());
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

/// 可重命名节点类型。
#[derive(Clone, Copy)]
enum RenameTarget {
    Source,
    OutputChannel,
    ExternalOutput,
}

/// 重命名节点：在编辑图副本上覆盖 `display_name` 并整体校验后重建编辑器。
///
/// app-service 的 `RouteEdit` 没有覆盖节点 `display_name` 的变体，且根 workspace
/// 契约不可修改，因此此处通过 `RouteEditor::new` 重建编辑图（仅显示字段变化，
/// 不改变拓扑与 send 关系）。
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
// 事件序列化
// ---------------------------------------------------------------------------

fn serialize_state(state: AudioEngineState) -> serde_json::Value {
    serde_json::json!({
        "state": state.as_str(),
        "running": state == AudioEngineState::Running,
    })
}

fn serialize_stats(stats: AudioEngineStats) -> serde_json::Value {
    serde_json::json!({
        "capture_packets": stats.capture_packets,
        "captured_frames": stats.captured_frames,
        "rendered_frames": stats.rendered_frames,
        "render_writes": stats.render_writes,
        "fifo_overflows": stats.fifo_overflows,
        "fifo_underflows": stats.fifo_underflows,
        "discontinuities": stats.discontinuities,
        "reconnect_attempts": stats.reconnect_attempts,
        "captured_peak": stats.captured_peak,
        "send_peaks": stats
            .send_peaks
            .iter()
            .map(|(id, peaks)| (id.clone(), vec![peaks[0], peaks[1]]))
            .collect::<std::collections::HashMap<_, _>>(),
    })
}

// ---------------------------------------------------------------------------
// 投影辅助
// ---------------------------------------------------------------------------

impl DeviceBrief {
    fn from_model(model: &DeviceModel) -> Self {
        use loopmaster_app_service::DeviceCompatibility;
        let compatibility = match &model.compatibility {
            DeviceCompatibility::CaptureReady => "capture_ready",
            DeviceCompatibility::RenderReady => "render_ready",
            DeviceCompatibility::Unsupported { .. } => "unsupported",
        };
        Self {
            id: model.id.0.clone(),
            name: model.name.clone(),
            flow: match model.flow {
                DeviceFlow::Capture => "capture",
                DeviceFlow::Render => "render",
            },
            category: model.category.as_str(),
            compatibility: compatibility.to_string(),
            status: device_status_str(model.status).to_string(),
            format_description: model.native_format_description.clone(),
        }
    }
}

fn device_status_str(status: loopmaster_app_service::DeviceStatus) -> &'static str {
    use loopmaster_app_service::DeviceStatus;
    match status {
        DeviceStatus::Active => "active",
        DeviceStatus::Unavailable => "unavailable",
        DeviceStatus::Unsupported => "unsupported",
        DeviceStatus::Error => "error",
    }
}

impl ProcessBrief {
    fn from_model(model: &ProcessModel) -> Self {
        Self {
            pid: model.pid,
            name: model.name.clone(),
            executable_path: model.executable_path.clone(),
        }
    }
}

impl EngineStateBrief {
    fn from_status(status: AudioEngineStatus) -> Self {
        Self {
            state: status.state.as_str(),
            running: status.running,
            failed: status.failed,
            last_error: status.last_error,
        }
    }
}

impl EngineStatsBrief {
    fn from_status(status: AudioEngineStatus) -> Self {
        let stats = status.stats;
        Self {
            capture_packets: stats.capture_packets,
            captured_frames: stats.captured_frames,
            rendered_frames: stats.rendered_frames,
            render_writes: stats.render_writes,
            fifo_overflows: stats.fifo_overflows,
            fifo_underflows: stats.fifo_underflows,
            discontinuities: stats.discontinuities,
            reconnect_attempts: stats.reconnect_attempts,
            captured_peak: stats.captured_peak,
            send_peaks: stats
                .send_peaks
                .iter()
                .map(|(id, peaks)| (id.clone(), vec![peaks[0], peaks[1]]))
                .collect(),
        }
    }
}

impl RouteProfileSnapshot {
    fn from_graph(graph: &RouteGraph) -> Self {
        let sources = graph
            .sources
            .iter()
            .map(|s| SourceBrief {
                id: s.id.0.clone(),
                kind: source_kind_str(s.kind.clone()).to_string(),
                display_name: s.display_name.clone(),
                endpoint_id: s.endpoint_id.as_ref().map(|e| e.0.clone()),
                process_id: s.process_id,
                executable_path: s.executable_path.clone(),
            })
            .collect();

        let output_channels = graph
            .buses
            .iter()
            .map(|b| ChannelBrief {
                id: b.id.0.clone(),
                display_name: b.display_name.clone(),
            })
            .collect();

        let external_outputs = graph
            .sinks
            .iter()
            .map(|s| ExternalOutputBrief {
                id: s.id.0.clone(),
                endpoint_id: s.endpoint_id.0.clone(),
                display_name: s.display_name.clone(),
                kind: match s.kind {
                    SinkKind::Device => "device".to_owned(),
                    SinkKind::Vban => "vban".to_owned(),
                },
                stream_name: s.stream_name.clone(),
            })
            .collect();

        let sends = graph
            .sends
            .iter()
            .map(|send| match send {
                SendSpec::SourceToBus {
                    id,
                    source_id,
                    bus_id,
                    gain_db,
                    muted,
                    enabled,
                    channel_map,
                } => SendBrief {
                    id: id.0.clone(),
                    source: Some(source_id.0.clone()),
                    output_channel: Some(bus_id.0.clone()),
                    external_output: None,
                    enabled: *enabled,
                    muted: *muted,
                    gain_db: *gain_db,
                    channel_map: channel_map.iter().map(|&(a, b)| [a, b]).collect(),
                },
                SendSpec::BusToSink {
                    id,
                    bus_id,
                    sink_id,
                    gain_db,
                    muted,
                    enabled,
                    channel_map,
                } => SendBrief {
                    id: id.0.clone(),
                    source: None,
                    output_channel: Some(bus_id.0.clone()),
                    external_output: Some(sink_id.0.clone()),
                    enabled: *enabled,
                    muted: *muted,
                    gain_db: *gain_db,
                    channel_map: channel_map.iter().map(|&(a, b)| [a, b]).collect(),
                },
            })
            .collect();

        Self {
            sources,
            output_channels,
            external_outputs,
            sends,
        }
    }
}

fn source_kind_str(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::DeviceCapture => "device_capture",
        SourceKind::DeviceLoopback => "device_loopback",
        SourceKind::ProcessLoopback => "process_loopback",
        SourceKind::Vban => "vban",
    }
}

impl ServiceErrorBrief {
    fn invalid_endpoint(endpoint_id: Option<String>, message: String) -> Self {
        Self {
            category: "device",
            message,
            endpoint_id,
            hresult: None,
            hint: Some("请刷新设备列表并选择与音频方向匹配的设备".into()),
        }
    }

    fn graph(message: String) -> Self {
        Self {
            category: "graph",
            message,
            endpoint_id: None,
            hresult: None,
            hint: None,
        }
    }
}

fn service_error_brief(error: ServiceError) -> ServiceErrorBrief {
    let category = match &error {
        ServiceError::Windows { .. } => "windows",
        ServiceError::Engine(_) => "engine",
        ServiceError::Graph(_) => "graph",
        ServiceError::NotReady(_) => "not_ready",
        ServiceError::Rejected { .. } => "rejected",
    };
    ServiceErrorBrief {
        category,
        message: error.to_string(),
        endpoint_id: error.endpoint_id().map(|s| s.to_owned()),
        hresult: error.hresult(),
        hint: error.hint().map(|s| s.to_owned()),
    }
}

/// 把配置错误映射为前端错误视图。
fn config_error_brief(error: ConfigError) -> ServiceErrorBrief {
    let (category, hint) = match &error {
        ConfigError::NotFound(_) => ("config_not_found", Some("尚无已保存的配置".into())),
        ConfigError::Io(_) => ("config_io", Some("配置文件读写失败".into())),
        ConfigError::Json(_) => ("config_json", Some("配置文件格式损坏，已忽略".into())),
        ConfigError::UnsupportedSchemaVersion(v) => {
            ("config_schema", Some(format!("配置文件版本 {v} 不受支持")))
        }
        ConfigError::Graph(_) => ("config_graph", Some("配置文件路由图校验失败".into())),
    };
    ServiceErrorBrief {
        category,
        message: error.to_string(),
        endpoint_id: None,
        hresult: None,
        hint,
    }
}

fn request_to_route_edit(request: RouteEditRequest) -> Result<RouteEdit, String> {
    Ok(match request {
        RouteEditRequest::AddSource {
            id,
            kind,
            display_name,
            endpoint_id,
            process_id,
            executable_path,
            stream_name,
        } => {
            let kind = match kind.as_str() {
                "device_capture" => SourceKind::DeviceCapture,
                "device_loopback" => SourceKind::DeviceLoopback,
                "process_loopback" => SourceKind::ProcessLoopback,
                "vban" => SourceKind::Vban,
                other => return Err(format!("未知 source 类型: {other}")),
            };
            // 仅 VBAN 源携带 stream_name；设备/进程源恒为 None。
            let stream_name = (kind == SourceKind::Vban).then_some(stream_name).flatten();
            RouteEdit::AddSource(SourceSpec {
                id: SourceId(id),
                kind,
                endpoint_id: endpoint_id.map(EndpointId),
                process_id,
                executable_path,
                stream_name,
                display_name,
            })
        }
        RouteEditRequest::RemoveSource { id } => RouteEdit::RemoveSource(SourceId(id)),
        RouteEditRequest::AddOutputChannel { id, display_name } => RouteEdit::AddBus(BusSpec {
            id: BusId(id),
            display_name,
        }),
        RouteEditRequest::RemoveOutputChannel { id } => RouteEdit::RemoveBus(BusId(id)),
        RouteEditRequest::AddExternalOutput {
            id,
            endpoint_id,
            display_name,
            kind,
            stream_name,
            remote_addr,
        } => {
            let is_vban = kind.as_deref() == Some("vban");
            RouteEdit::AddSink(SinkSpec {
                id: SinkId(id),
                endpoint_id: EndpointId(endpoint_id),
                display_name,
                kind: if is_vban {
                    SinkKind::Vban
                } else {
                    SinkKind::Device
                },
                stream_name: if is_vban { stream_name } else { None },
                remote_addr: if is_vban { remote_addr } else { None },
            })
        }
        RouteEditRequest::RemoveExternalOutput { id } => RouteEdit::RemoveSink(SinkId(id)),
        RouteEditRequest::AddSend {
            id,
            source_id,
            output_channel_id,
        } => RouteEdit::SetSend(SendSpec::SourceToBus {
            id: SendId(id),
            source_id: SourceId(source_id),
            bus_id: BusId(output_channel_id),
            gain_db: 0.0,
            muted: false,
            enabled: true,
            channel_map: Vec::new(),
        }),
        RouteEditRequest::AddSendToOutput {
            id,
            output_channel_id,
            external_output_id,
        } => RouteEdit::SetSend(SendSpec::BusToSink {
            id: SendId(id),
            bus_id: BusId(output_channel_id),
            sink_id: SinkId(external_output_id),
            gain_db: 0.0,
            muted: false,
            enabled: true,
            channel_map: Vec::new(),
        }),
        RouteEditRequest::RemoveSend { id } => RouteEdit::RemoveSend(SendId(id)),
        RouteEditRequest::SetSendEnabled { id, enabled } => RouteEdit::SetSendEnabled {
            send_id: SendId(id),
            enabled,
        },
        RouteEditRequest::SetSendMuted { id, muted } => RouteEdit::SetSendMuted {
            send_id: SendId(id),
            muted,
        },
        RouteEditRequest::SetSendGain { id, gain_db } => RouteEdit::SetSendGain {
            send_id: SendId(id),
            gain_db,
        },
        RouteEditRequest::SetSendChannelMap { id, channel_map } => RouteEdit::SetSendChannelMap {
            send_id: SendId(id),
            channel_map: channel_map
                .into_iter()
                .map(|[input, output]| (input, output))
                .collect(),
        },
        // 节点重命名（SetSourceName / SetOutputChannelName / SetExternalOutputName）
        // 在 apply_route_edit 中单独处理，不走此函数。
        RouteEditRequest::SetSourceName { .. }
        | RouteEditRequest::SetOutputChannelName { .. }
        | RouteEditRequest::SetExternalOutputName { .. }
        | RouteEditRequest::ReplaceProcessSourceWithDevice { .. } => {
            unreachable!("重命名 op 应在 apply_route_edit 中提前处理")
        }
    })
}

// ---------------------------------------------------------------------------
// 入口
// ---------------------------------------------------------------------------

/// 创建系统托盘图标和右键菜单，实现应用常驻后台。
fn setup_tray(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let show_i = MenuItem::with_id(app, "show", "显示 LoopMaster", true, None::<&str>)?;
    let hide_i = MenuItem::with_id(app, "hide", "隐藏窗口", true, None::<&str>)?;
    let quit_i = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_i, &hide_i, &quit_i])?;

    // 托盘图标的候选加载路径（按优先级尝试），覆盖 dev 与各种打包布局：
    // 1. 打包后资源目录：<install>/resources/icons/tray-icon.png
    // 2. 打包/开发目录：<exe_dir>/icons/tray-icon.png（Tauri 默认会把 icons/ 复制到安装根）
    // 3. dev 模式相对路径：icons/tray-icon.png
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(p) = app
        .path()
        .resolve("icons/tray-icon.png", BaseDirectory::Resource)
    {
        candidates.push(p);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("icons/tray-icon.png"));
            candidates.push(dir.join("resources/icons/tray-icon.png"));
        }
    }
    candidates.push(std::path::PathBuf::from("icons/tray-icon.png"));

    let icon = candidates
        .iter()
        .find_map(|p| tauri::image::Image::from_path(p).ok())
        .ok_or_else(|| "所有候选路径均无法加载托盘图标".to_string())?;

    TrayIconBuilder::new()
        .icon(icon)
        .tooltip("LoopMaster")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
            }
            "hide" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.hide();
                }
            }
            "quit" => {
                let app_handle = app.clone();
                let shutdown_state = app.state::<Arc<AppState>>().inner().clone();
                // 后台有序释放引擎、桥接、Web 服务与 mDNS，完成后再退出进程。
                if std::thread::Builder::new()
                    .name("loopmaster-graceful-quit".into())
                    .spawn(move || {
                        shutdown_app_resources(&shutdown_state);
                        app_handle.exit(0);
                    })
                    .is_err()
                {
                    shutdown_app_resources(&app.state::<Arc<AppState>>());
                    app.exit(0);
                }
            }
            _ => {}
        })
        .build(app)?;

    Ok(())
}

/// 进程退出前有序释放运行时资源：停止音频引擎、VBAN 桥接、内嵌 Web 控制台与 mDNS。
fn shutdown_app_resources(state: &AppState) {
    log_line("shutdown: 开始有序释放引擎与网络资源");
    state.clear_monitor_taps();
    if let Some(engine) = state.take_engine() {
        let _ = engine.command(EngineCommand::Stop);
        drop(engine);
    }
    stop_network_bridge(state);
    if let Some(web) = state.web().take() {
        web.shutdown();
    }
    let advertiser = {
        let mut slot = state.discovery();
        slot.as_mut().and_then(|d| d.take_advertiser())
    };
    drop(advertiser);
    let _ = state.discovery().take();
    log_line("shutdown: 资源释放完成");
}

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

            // 初始化本机网络身份（首次生成 node_id 并持久化），始终启动
            // Browser 监听局域网节点；Advertiser 由用户在设备页手动开启。
            let managed = app.state::<Arc<AppState>>().inner().clone();
            {
                let identity = ensure_node_identity(&managed);
                let handle = app.handle().clone();
                // Browser 持续监听（便于随时发现其他电脑）。
                start_browser(handle.clone(), &managed);
                // 若上次配置为已开启，恢复本机服务发布与内嵌 Web 控制台。
                if identity.network_enabled {
                    let _ = start_advertising(handle, &managed);
                    if let Err(error) = start_web_console(&managed) {
                        log_line(&format!("启动恢复: Web 控制台启动失败: {error:?}"));
                    }
                }
            }

            // 系统托盘常驻：创建托盘图标与菜单（显示/隐藏/退出）
            let tray_ok = setup_tray(app).is_ok();
            if !tray_ok {
                eprintln!("创建系统托盘失败");
            }

            // 启动时对账系统开机自启状态，避免注册表与配置文件漂移。
            if let Ok(os_autostart) = app.autolaunch().is_enabled() {
                if os_autostart != settings.start_on_boot {
                    if let Err(err) = set_autostart(app.handle(), settings.start_on_boot) {
                        log_line(&format!("启动对账自启状态失败: {}", err.message));
                    }
                }
            }

            // 仅在系统托盘可用时拦截关闭事件并隐藏至托盘；托盘不可用时允许正常退出并释放资源，
            // 避免主窗口隐藏后应用彻底不可达。
            if let Some(window) = app.get_webview_window("main") {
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

                // tauri.conf.json 中主窗口默认 visible: false，避免 launch_hidden 闪窗；
                // 非隐藏启动或托盘创建失败时在此显式显示。
                if !(settings.launch_hidden && tray_ok) {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }

            // 权威状态 revision 订阅：把远程 Web 控制台等外部状态变更实时推送给桌面前端。
            {
                let rev_app = app.handle().clone();
                let mut rev_rx = app.state::<Arc<AppState>>().subscribe();
                tauri::async_runtime::spawn(async move {
                    while rev_rx.changed().await.is_ok() {
                        let revision = *rev_rx.borrow_and_update();
                        let _ = rev_app.emit(
                            "state-revision-changed",
                            serde_json::json!({ "revision": revision }),
                        );
                    }
                });
            }

            // 后台进程监控：进程重启后按可执行路径自动重绑 ProcessLoopback 声源
            let watcher_state = app.state::<Arc<AppState>>().inner().clone();
            spawn_process_watcher(app.handle().clone(), watcher_state);

            // 6.3 监听抽头 pump：随引擎 session 重建把 MonitorTap 句柄写入
            // StateHub（Web 监听管线按 bus_id 查询）。引擎停止时清空。
            let pump_state = app.state::<Arc<AppState>>().inner().clone();
            std::thread::Builder::new()
                .name("loopmaster-monitor-tap-pump".into())
                .spawn(move || loop {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    let (polled, running) = {
                        let engine = pump_state.engine();
                        let Some(engine) = engine.as_ref() else {
                            continue;
                        };
                        (engine.poll_monitor_tap_handles(), engine.status().running)
                    };
                    if let Some(handles) = polled {
                        let count = handles.taps.len();
                        pump_state.set_monitor_taps(handles.taps);
                        log_line(&format!("monitor-tap: 已注册 {count} 条 bus 监听抽头"));
                    }
                    if !running {
                        pump_state.clear_monitor_taps();
                    }
                })
                .expect("创建监听抽头 pump 线程失败");

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_version,
            check_latest_release,
            get_node_identity,
            get_network_nodes,
            check_network_firewall,
            enable_network_firewall,
            get_local_ca_status,
            install_local_ca,
            remove_local_ca,
            start_pairing,
            stop_pairing,
            get_pairing_status,
            list_trusted_devices,
            forget_device,
            reset_trust,
            get_pairing_required,
            set_pairing_required,
            add_manual_vban_node,
            set_network_enabled,
            list_devices,
            list_audio_processes,
            get_route_snapshot,
            get_engine_state,
            get_engine_stats,
            start_engine,
            stop_engine,
            request_reconnect,
            apply_route_edit,
            process_icon_data_uri,
            save_config,
            load_config,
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
        assert_eq!(snap.sends.len(), 2);

        // SourceToBus：source + output_channel，无 external_output
        let s1 = snap.sends.iter().find(|s| s.id == "s1").unwrap();
        assert_eq!(s1.source.as_deref(), Some("src-a"));
        assert_eq!(s1.output_channel.as_deref(), Some("ch-1"));
        assert!(s1.external_output.is_none());
        assert!(s1.muted);
        assert_eq!(s1.gain_db, -3.0);

        // BusToSink：output_channel + external_output，无 source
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
        // 添加 source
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

        // 添加输出通道（bus）与输出目标（sink）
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

        // 建立连线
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

        // 关闭一条 send 静音并启用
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

        // 含 source + sink 的图可提交为快照（引擎创建所需）
        assert!(editor.commit().is_ok());

        // 移除 source 会级联删除关联 send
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
        // 拓扑与 send 关系保持不变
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
        // 三条 send 均保留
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
}
