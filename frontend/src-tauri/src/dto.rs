//! 前端 DTO 与投影辅助（稳定、可审查，不直接暴露 Windows/引擎内部类型）。

use serde::{Deserialize, Serialize};

use loopmaster_app_service::{
    ConfigError, DeviceCompatibility, DeviceFlow, DeviceModel, DeviceStatus, NodeInfo,
    ProcessModel, RouteEdit, ServiceError,
};
use loopmaster_audio_core::{
    BusId, BusSpec, DspNodeTarget, EndpointId, NodeDspConfig, RouteGraph, SendId, SendSpec, SinkId,
    SinkKind, SinkSpec, SourceId, SourceKind, SourceSpec,
};
use loopmaster_audio_windows::{AudioEngineState, AudioEngineStats, AudioEngineStatus};

/// 设备概要。
#[derive(Clone, Serialize)]
pub(crate) struct DeviceBrief {
    pub id: String,
    pub name: String,
    pub flow: &'static str,
    pub category: &'static str,
    pub compatibility: String,
    pub status: String,
    pub format_description: Option<String>,
}

/// 音频进程概要（Process Loopback 目标）。
#[derive(Clone, Serialize)]
pub(crate) struct ProcessBrief {
    pub pid: u32,
    pub name: String,
    pub executable_path: Option<String>,
}

/// 检查更新结果。
#[derive(Serialize)]
pub(crate) struct LatestRelease {
    /// 最新版本标签（如 "v1.2.1"）。
    pub latest: String,
    /// 对应的 Releases 页面地址（供浏览器打开下载）。
    pub page: String,
}

/// 网络防火墙检测结果。
#[derive(Clone, Serialize)]
pub(crate) struct FirewallCheckResult {
    /// UDP 6980 端口当前是否可绑定（未被占用）。
    pub port_available: bool,
    /// 三条放行规则是否都已存在（VBAN UDP + Web TCP + 监听媒体 WebRTC UDP）。
    pub rule_exists: bool,
    /// VBAN（UDP 6980）入站规则是否存在。
    pub vban_rule_exists: bool,
    /// Web 控制台（TCP）入站规则是否存在。
    pub web_rule_exists: bool,
    /// 监听媒体（WebRTC，程序级 UDP）入站规则是否存在。
    pub webrtc_rule_exists: bool,
    /// 防火墙检测是否成功（平台支持）。
    pub checked: bool,
    /// 面向用户的引导信息。
    pub message: String,
}

/// 局域网发现的 VBAN 节点概要。
#[derive(Clone, Serialize)]
pub(crate) struct NetworkNodeBrief {
    pub node_id: String,
    pub name: String,
    pub addresses: Vec<String>,
    pub port: u16,
    pub sample_rate: u32,
    pub channels: u8,
    pub caps: String,
}

impl NetworkNodeBrief {
    pub(crate) fn from_node(node: &NodeInfo) -> Self {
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
pub(crate) struct SendBrief {
    pub id: String,
    pub source: Option<String>,
    pub output_channel: Option<String>,
    pub external_output: Option<String>,
    pub enabled: bool,
    pub muted: bool,
    pub gain_db: f32,
    pub channel_map: Vec<[u16; 2]>,
}

/// Route Profile 视图模型：Sources、Output Channels、External Outputs。
/// 不暴露内部 Bus/Sink 为产品概念，但 send 需能指回其两端。
#[derive(Clone, Serialize)]
pub(crate) struct RouteProfileSnapshot {
    pub sources: Vec<SourceBrief>,
    pub output_channels: Vec<ChannelBrief>,
    pub external_outputs: Vec<ExternalOutputBrief>,
    pub sends: Vec<SendBrief>,
}

#[derive(Clone, Serialize)]
pub(crate) struct SourceBrief {
    pub id: String,
    pub kind: String,
    pub display_name: String,
    pub endpoint_id: Option<String>,
    pub process_id: Option<u32>,
    #[serde(default)]
    pub executable_path: Option<String>,
    #[serde(default)]
    pub device_name: Option<String>,
    #[serde(default)]
    pub dsp: NodeDspConfig,
}

#[derive(Clone, Serialize)]
pub(crate) struct ChannelBrief {
    pub id: String,
    pub display_name: String,
    #[serde(default)]
    pub dsp: NodeDspConfig,
}

#[derive(Clone, Serialize)]
pub(crate) struct ExternalOutputBrief {
    pub id: String,
    pub endpoint_id: String,
    pub display_name: String,
    #[serde(default = "default_device_kind")]
    pub kind: String,
    #[serde(default)]
    pub stream_name: Option<String>,
    #[serde(default)]
    pub device_name: Option<String>,
    #[serde(default)]
    pub dsp: NodeDspConfig,
}

#[allow(dead_code)]
fn default_device_kind() -> String {
    "device".to_owned()
}

/// 引擎状态视图。
#[derive(Clone, Serialize)]
pub(crate) struct EngineStateBrief {
    pub state: &'static str,
    pub running: bool,
    pub failed: bool,
    pub last_error: Option<String>,
}

/// 引擎统计视图（有界快照，供状态徽标/诊断展示）。
#[derive(Clone, Serialize)]
pub(crate) struct EngineStatsBrief {
    pub capture_packets: u64,
    pub captured_frames: u64,
    pub rendered_frames: u64,
    pub render_writes: u64,
    pub fifo_overflows: u64,
    pub fifo_underflows: u64,
    pub discontinuities: u64,
    pub reconnect_attempts: u64,
    pub captured_peak: f32,
    /// 每条 send 的逐通道（L/R）峰值，键为 send id，值为 `[left, right]`（0.0~1.0）。
    pub send_peaks: std::collections::HashMap<String, Vec<f32>>,
}

/// 统一服务错误视图（保留分类、endpoint ID、HRESULT 与中文建议）。
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ServiceErrorBrief {
    pub category: &'static str,
    pub message: String,
    pub endpoint_id: Option<String>,
    pub hresult: Option<i32>,
    pub hint: Option<String>,
}

/// 前端发起的路由编辑意图。
#[derive(Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(crate) enum RouteEditRequest {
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
    RebindSourceDevice {
        id: String,
        kind: String,
        endpoint_id: String,
        device_name: String,
    },
    RebindExternalOutputDevice {
        id: String,
        endpoint_id: String,
        device_name: String,
    },
    SetNodeDsp {
        target: DspNodeTarget,
        id: String,
        dsp: NodeDspConfig,
    },
}

// ---------------------------------------------------------------------------
// 事件序列化
// ---------------------------------------------------------------------------

pub(crate) fn serialize_state(state: AudioEngineState) -> serde_json::Value {
    serde_json::json!({
        "state": state.as_str(),
        "running": state == AudioEngineState::Running,
    })
}

pub(crate) fn serialize_stats(stats: AudioEngineStats) -> serde_json::Value {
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
// 投影与错误映射
// ---------------------------------------------------------------------------

impl DeviceBrief {
    pub(crate) fn from_model(model: &DeviceModel) -> Self {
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

fn device_status_str(status: DeviceStatus) -> &'static str {
    match status {
        DeviceStatus::Active => "active",
        DeviceStatus::Unavailable => "unavailable",
        DeviceStatus::Unsupported => "unsupported",
        DeviceStatus::Error => "error",
    }
}

impl ProcessBrief {
    pub(crate) fn from_model(model: &ProcessModel) -> Self {
        Self {
            pid: model.pid,
            name: model.name.clone(),
            executable_path: model.executable_path.clone(),
        }
    }
}

impl EngineStateBrief {
    pub(crate) fn from_status(status: AudioEngineStatus) -> Self {
        Self {
            state: status.state.as_str(),
            running: status.running,
            failed: status.failed,
            last_error: status.last_error,
        }
    }
}

impl EngineStatsBrief {
    pub(crate) fn from_status(status: AudioEngineStatus) -> Self {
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
    pub(crate) fn from_graph(graph: &RouteGraph) -> Self {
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
                device_name: s.device_name.clone(),
                dsp: graph
                    .dsp
                    .get(DspNodeTarget::Source, &s.id.0)
                    .cloned()
                    .unwrap_or_default(),
            })
            .collect();

        let output_channels = graph
            .buses
            .iter()
            .map(|b| ChannelBrief {
                id: b.id.0.clone(),
                display_name: b.display_name.clone(),
                dsp: graph
                    .dsp
                    .get(DspNodeTarget::Bus, &b.id.0)
                    .cloned()
                    .unwrap_or_default(),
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
                device_name: s.device_name.clone(),
                dsp: graph
                    .dsp
                    .get(DspNodeTarget::Sink, &s.id.0)
                    .cloned()
                    .unwrap_or_default(),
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
    pub(crate) fn invalid_endpoint(endpoint_id: Option<String>, message: String) -> Self {
        Self {
            category: "device",
            message,
            endpoint_id,
            hresult: None,
            hint: Some("请刷新设备列表并选择与音频方向匹配的设备".into()),
        }
    }

    pub(crate) fn graph(message: String) -> Self {
        Self {
            category: "graph",
            message,
            endpoint_id: None,
            hresult: None,
            hint: None,
        }
    }
}

pub(crate) fn service_error_brief(error: ServiceError) -> ServiceErrorBrief {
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
pub(crate) fn config_error_brief(error: ConfigError) -> ServiceErrorBrief {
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

pub(crate) fn request_to_route_edit(request: RouteEditRequest) -> Result<RouteEdit, String> {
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
            // 仅 VBAN 源携带 stream_name；硬件设备源记录 device_name 用于重启后安全重绑。
            let stream_name = (kind == SourceKind::Vban).then_some(stream_name).flatten();
            let device_name =
                matches!(kind, SourceKind::DeviceCapture | SourceKind::DeviceLoopback)
                    .then(|| display_name.clone());
            RouteEdit::AddSource(SourceSpec {
                id: SourceId(id),
                kind,
                endpoint_id: endpoint_id.map(EndpointId),
                process_id,
                executable_path,
                stream_name,
                device_name,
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
            let device_name = (!is_vban).then(|| display_name.clone());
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
                device_name,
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
        RouteEditRequest::SetNodeDsp { target, id, dsp } => RouteEdit::SetNodeDsp {
            target,
            node_id: id,
            dsp,
        },
        RouteEditRequest::SetSourceName { .. }
        | RouteEditRequest::SetOutputChannelName { .. }
        | RouteEditRequest::SetExternalOutputName { .. }
        | RouteEditRequest::ReplaceProcessSourceWithDevice { .. }
        | RouteEditRequest::RebindSourceDevice { .. }
        | RouteEditRequest::RebindExternalOutputDevice { .. } => {
            unreachable!("重命名/替换/重绑 op 应在 apply_request_to_editor 中提前处理")
        }
    })
}
