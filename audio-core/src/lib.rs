//! LoopMaster 的平台无关音频模型和路由图接口。
//!
//! 本 crate 不依赖 Windows、WASAPI 或 Slint，也不负责打开设备。

use serde::{Deserialize, Serialize};
use thiserror::Error;

mod dsp;
mod dsp_config;
mod dsp_probe;
mod fifo;
mod mixer;
mod resampler;
mod route_snapshot;
mod test_tone;
pub mod vban;

pub use dsp::{tap_bypassed_block, NodeDspProcessor};
pub use dsp_config::{
    CompressorConfig, DenoiseConfig, DspNodeTarget, EqBandConfig, EqBandKind, EqConfig, HpfConfig,
    NodeDspConfig, NoiseGateConfig, RouteDspConfig, DSP_EQ_BAND_COUNT,
};
pub use dsp_probe::{
    DspProbeChannel, DspProbeConsumer, DspProbeFrame, DspProbeProducer, DspProbeSlot,
    DspProbeTarget, DspTelemetrySnapshot, DSP_PROBE_FFT_SIZE, DSP_PROBE_SPECTRUM_BINS,
};
pub use fifo::{
    AudioFifo, AudioFifoConsumer, AudioFifoProducer, FifoConfigError, LossyFifo, PopResult,
    PushResult, UnalignedSamples,
};
pub use mixer::{MixerError, MixerPlan};
pub use resampler::{
    FixedInputResampler, FixedOutputResampler, ResamplerConfigError, ResamplerProcessError,
};
pub use route_snapshot::RouteGraphSnapshot;
pub use test_tone::{fill_block, TestToneConfig, TestToneKind, TonePhase};
pub use vban::clock_drift::ClockDriftCompensator;
pub use vban::jitter::{VBanJitterBuffer, VBanJitterError, VBanJitterStats};
pub use vban::packet::{
    max_samples_per_channel, sample_rate_to_index, VBanBitFormat, VBanHeader, VBanPacketError,
    VBanProtocol, VBanStreamConfig, SAMPLE_RATE_INDEX_TO_HZ, VBAN_FRAME_WINDOW, VBAN_HEADER_SIZE,
    VBAN_MAGIC, VBAN_MAX_PACKET_SIZE, VBAN_MAX_PAYLOAD_SIZE, VBAN_MAX_SAMPLES_PER_CHANNEL,
    VBAN_STREAM_NAME_SIZE,
};

pub const INTERNAL_SAMPLE_RATE: u32 = 48_000;
pub const INTERNAL_CHANNELS: usize = 2;
pub const DEFAULT_BLOCK_FRAMES: usize = 480;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

impl AudioFormat {
    pub const INTERNAL: Self = Self {
        sample_rate: INTERNAL_SAMPLE_RATE,
        channels: INTERNAL_CHANNELS as u16,
    };
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EndpointId(pub String);

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SourceId(pub String);

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BusId(pub String);

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SinkId(pub String);

/// 路由连接的稳定标识。
///
/// 同一对节点之间允许存在多条连接，因此参数更新与删除必须通过 `SendId` 定位，
/// 不能只依赖两端节点 ID。
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SendId(pub String);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceKind {
    DeviceCapture,
    DeviceLoopback,
    ProcessLoopback,
    /// VBAN 网络接收源：接收远端电脑经 UDP 发送的音频，作为本机混音输入。
    /// 不依赖真实 WASAPI endpoint，`endpoint_id` 为 `None`。
    Vban,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSpec {
    pub id: SourceId,
    pub kind: SourceKind,
    pub endpoint_id: Option<EndpointId>,
    pub process_id: Option<u32>,
    /// ProcessLoopback 声源的稳定身份（可执行文件完整路径）。
    /// PID 在进程重启后会失效，此路径用于把失效的声源自动重新绑定到新 PID。
    /// 旧配置（无此字段）通过 `#[serde(default)]` 回退为 `None`。
    #[serde(default)]
    pub executable_path: Option<String>,
    /// VBAN 网络接收源的流名（`SourceKind::Vban` 时使用）；其它类型为 `None`。
    #[serde(default)]
    pub stream_name: Option<String>,
    /// 硬件设备的原始系统友好名（`DeviceCapture` / `DeviceLoopback` 使用）。
    /// 当用户重命名卡片 `display_name` 或 USB 驱动重启重建 WASAPI GUID 时，
    /// 仍可用该字段进行唯一安全自动重绑。旧配置通过 `#[serde(default)]` 回退为 `None`。
    #[serde(default)]
    pub device_name: Option<String>,
    pub display_name: String,
}

/// 输出目标的类型。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SinkKind {
    /// 物理/虚拟 WASAPI 渲染设备。
    #[default]
    Device,
    /// VBAN 网络发送目标：把混音结果经 UDP 发送到远端电脑。
    Vban,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SinkSpec {
    pub id: SinkId,
    pub endpoint_id: EndpointId,
    pub display_name: String,
    /// 输出目标类型（默认 `Device`）。旧配置缺省时回退到 `Device`。
    #[serde(default)]
    pub kind: SinkKind,
    /// VBAN 发送目标的流名（`SinkKind::Vban` 时使用）；`Device` 为 `None`。
    #[serde(default)]
    pub stream_name: Option<String>,
    /// VBAN 发送目标的远端地址（`"ip:port"`，`SinkKind::Vban` 时使用）；
    /// `Device` 为 `None`。
    #[serde(default)]
    pub remote_addr: Option<String>,
    /// 硬件输出设备的原始系统友好名（`SinkKind::Device` 使用）。
    /// 用于在重启后 WASAPI GUID 变化且用户自定义过 `display_name` 时进行安全自动重绑。
    #[serde(default)]
    pub device_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SendSpec {
    /// 将真实输入源送入软件内部混音节点。
    SourceToBus {
        id: SendId,
        source_id: SourceId,
        bus_id: BusId,
        gain_db: f32,
        muted: bool,
        enabled: bool,
        channel_map: Vec<(u16, u16)>,
    },
    /// 将软件内部混音节点送往真实 render endpoint。
    BusToSink {
        id: SendId,
        bus_id: BusId,
        sink_id: SinkId,
        gain_db: f32,
        muted: bool,
        enabled: bool,
        channel_map: Vec<(u16, u16)>,
    },
}

impl SendSpec {
    pub fn id(&self) -> &SendId {
        match self {
            Self::SourceToBus { id, .. } | Self::BusToSink { id, .. } => id,
        }
    }

    pub fn gain_db(&self) -> f32 {
        match self {
            Self::SourceToBus { gain_db, .. } | Self::BusToSink { gain_db, .. } => *gain_db,
        }
    }

    pub fn muted(&self) -> bool {
        match self {
            Self::SourceToBus { muted, .. } | Self::BusToSink { muted, .. } => *muted,
        }
    }

    pub fn enabled(&self) -> bool {
        match self {
            Self::SourceToBus { enabled, .. } | Self::BusToSink { enabled, .. } => *enabled,
        }
    }

    pub fn channel_map(&self) -> &[(u16, u16)] {
        match self {
            Self::SourceToBus { channel_map, .. } | Self::BusToSink { channel_map, .. } => {
                channel_map
            }
        }
    }
}

/// 软件内部混音节点。Bus 永远不是 Windows endpoint，也不包含设备标识。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusSpec {
    pub id: BusId,
    pub display_name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RouteGraph {
    pub sources: Vec<SourceSpec>,
    pub buses: Vec<BusSpec>,
    pub sinks: Vec<SinkSpec>,
    pub sends: Vec<SendSpec>,
    /// 节点级轻量 DSP 配置（`serde(default)` 兼容旧配置，空时省略）。
    #[serde(default, skip_serializing_if = "RouteDspConfig::is_empty")]
    pub dsp: RouteDspConfig,
}

#[derive(Debug, Error, PartialEq)]
pub enum RouteGraphError {
    #[error("source ID 重复: {0}")]
    DuplicateSource(String),
    #[error("sink ID 重复: {0}")]
    DuplicateSink(String),
    #[error("bus ID 重复: {0}")]
    DuplicateBus(String),
    #[error("send ID 重复: {0}")]
    DuplicateSend(String),
    #[error("source endpoint ID 重复: {0}")]
    DuplicateSourceEndpoint(String),
    #[error("sink endpoint ID 重复: {0}")]
    DuplicateSinkEndpoint(String),
    #[error("VBAN 目标流名非法（须为 1..=16 字节可打印 ASCII）: {0}")]
    InvalidVbanStreamName(String),
    #[error("VBAN 目标远端地址非法（须为 ip:port）: {0}")]
    InvalidVbanRemoteAddr(String),
    #[error("source 不存在: {0}")]
    MissingSource(String),
    #[error("bus 不存在: {0}")]
    MissingBus(String),
    #[error("sink 不存在: {0}")]
    MissingSink(String),
    #[error("send 不存在: {0}")]
    MissingSend(String),
    #[error("增益超出范围: {0} dB")]
    InvalidGain(f32),
    #[error("节点类型不支持该操作: {0}")]
    InvalidNode(String),
    #[error("DSP 配置非法: {0}")]
    InvalidDsp(String),
}

impl RouteGraph {
    pub fn validate(&self) -> Result<(), RouteGraphError> {
        let mut source_ids = std::collections::HashSet::new();
        let mut source_endpoints = std::collections::HashSet::new();
        for source in &self.sources {
            if !source_ids.insert(source.id.clone()) {
                return Err(RouteGraphError::DuplicateSource(source.id.0.clone()));
            }
            if source.kind == SourceKind::Vban {
                // VBAN 接收源必须携带合法流名（1..=16 字节可打印 ASCII）。
                let name = source.stream_name.as_deref().unwrap_or_default();
                let valid = !name.is_empty()
                    && name.len() <= crate::vban::packet::VBAN_STREAM_NAME_SIZE
                    && name.bytes().all(|b| (32..=126).contains(&b));
                if !valid {
                    return Err(RouteGraphError::InvalidVbanStreamName(format!(
                        "source={} stream_name={:?}",
                        source.id.0, source.stream_name
                    )));
                }
            } else if let Some(endpoint_id) = &source.endpoint_id {
                if !source_endpoints.insert(endpoint_id.clone()) {
                    return Err(RouteGraphError::DuplicateSourceEndpoint(
                        endpoint_id.0.clone(),
                    ));
                }
            }
        }
        let mut sink_ids = std::collections::HashSet::new();
        let mut sink_endpoints = std::collections::HashSet::new();
        for sink in &self.sinks {
            if !sink_ids.insert(sink.id.clone()) {
                return Err(RouteGraphError::DuplicateSink(sink.id.0.clone()));
            }
            // 仅对真实渲染设备校验 endpoint 去重；VBAN 网络目标不依赖真实
            // endpoint，其身份由 stream_name 标识。
            if sink.kind == SinkKind::Vban {
                // VBAN 目标必须携带合法流名（1..=16 字节可打印 ASCII）与远端地址。
                let name = sink.stream_name.as_deref().unwrap_or_default();
                let valid = !name.is_empty()
                    && name.len() <= crate::vban::packet::VBAN_STREAM_NAME_SIZE
                    && name.bytes().all(|b| (32..=126).contains(&b));
                if !valid {
                    return Err(RouteGraphError::InvalidVbanStreamName(format!(
                        "sink={} stream_name={:?}",
                        sink.id.0, sink.stream_name
                    )));
                }
                // 远端地址必须存在且可解析为 SocketAddr。
                let addr_ok = sink
                    .remote_addr
                    .as_deref()
                    .and_then(|s| s.parse::<std::net::SocketAddr>().ok())
                    .is_some();
                if !addr_ok {
                    return Err(RouteGraphError::InvalidVbanRemoteAddr(sink.id.0.clone()));
                }
            } else if !sink_endpoints.insert(sink.endpoint_id.clone()) {
                return Err(RouteGraphError::DuplicateSinkEndpoint(
                    sink.endpoint_id.0.clone(),
                ));
            }
        }
        let mut bus_ids = std::collections::HashSet::new();
        for bus in &self.buses {
            if !bus_ids.insert(bus.id.clone()) {
                return Err(RouteGraphError::DuplicateBus(bus.id.0.clone()));
            }
        }
        let mut send_ids = std::collections::HashSet::new();
        for send in &self.sends {
            if !send_ids.insert(send.id().clone()) {
                return Err(RouteGraphError::DuplicateSend(send.id().0.clone()));
            }
            match send {
                SendSpec::SourceToBus {
                    source_id, bus_id, ..
                } => {
                    if !self.sources.iter().any(|source| source.id == *source_id) {
                        return Err(RouteGraphError::MissingSource(source_id.0.clone()));
                    }
                    if !self.buses.iter().any(|bus| bus.id == *bus_id) {
                        return Err(RouteGraphError::MissingBus(bus_id.0.clone()));
                    }
                }
                SendSpec::BusToSink {
                    bus_id, sink_id, ..
                } => {
                    if !self.buses.iter().any(|bus| bus.id == *bus_id) {
                        return Err(RouteGraphError::MissingBus(bus_id.0.clone()));
                    }
                    if !self.sinks.iter().any(|sink| sink.id == *sink_id) {
                        return Err(RouteGraphError::MissingSink(sink_id.0.clone()));
                    }
                }
            }
            if !send.gain_db().is_finite() || !(-60.0..=12.0).contains(&send.gain_db()) {
                return Err(RouteGraphError::InvalidGain(send.gain_db()));
            }
        }
        for (id, cfg) in &self.dsp.sources {
            if !source_ids.contains(&SourceId(id.clone())) {
                return Err(RouteGraphError::MissingSource(id.clone()));
            }
            cfg.validate()?;
        }
        for (id, cfg) in &self.dsp.buses {
            if !bus_ids.contains(&BusId(id.clone())) {
                return Err(RouteGraphError::MissingBus(id.clone()));
            }
            cfg.validate()?;
        }
        for (id, cfg) in &self.dsp.sinks {
            if !sink_ids.contains(&SinkId(id.clone())) {
                return Err(RouteGraphError::MissingSink(id.clone()));
            }
            cfg.validate()?;
        }
        Ok(())
    }

    /// 就地清洗所有 VBAN source/sink 的流名，使其满足
    /// "1..=16 字节可打印 ASCII" 约束（去除非法字符、按字节截断、
    /// 空则回退 `Stream1`）。用于兼容历史配置里以节点主机名
    /// （可能含中文或超过 16 字节）直接充当流名的脏数据。
    pub fn sanitize_vban_stream_names(&mut self) {
        for source in &mut self.sources {
            if source.kind == SourceKind::Vban {
                source.stream_name = Some(sanitize_stream_name(source.stream_name.as_deref()));
            }
        }
        for sink in &mut self.sinks {
            if sink.kind == SinkKind::Vban {
                sink.stream_name = Some(sanitize_stream_name(sink.stream_name.as_deref()));
            }
        }
    }
}

/// 单个流名的清洗规则（与前端 `sanitizeVbanStreamName` 语义一致）。
fn sanitize_stream_name(raw: Option<&str>) -> String {
    let mut bytes = 0usize;
    let mut out = String::new();
    for ch in raw.unwrap_or_default().chars() {
        let code = ch as u32;
        if !(32..=126).contains(&code) {
            continue;
        }
        if bytes + ch.len_utf8() > crate::vban::packet::VBAN_STREAM_NAME_SIZE {
            break;
        }
        out.push(ch);
        bytes += ch.len_utf8();
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        "Stream1".to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod route_graph_tests {
    use super::*;

    fn source(id: &str, endpoint: Option<&str>) -> SourceSpec {
        SourceSpec {
            id: SourceId(id.into()),
            kind: SourceKind::DeviceCapture,
            endpoint_id: endpoint.map(|value| EndpointId(value.into())),
            process_id: None,
            executable_path: None,
            stream_name: None,
            device_name: None,
            display_name: id.into(),
        }
    }

    fn sink(id: &str, endpoint: &str) -> SinkSpec {
        SinkSpec {
            id: SinkId(id.into()),
            endpoint_id: EndpointId(endpoint.into()),
            display_name: id.into(),
            kind: SinkKind::Device,
            stream_name: None,
            remote_addr: None,
            device_name: None,
        }
    }

    fn bus(id: &str) -> BusSpec {
        BusSpec {
            id: BusId(id.into()),
            display_name: id.into(),
        }
    }

    fn source_to_bus_send(id: &str, source_id: &str, bus_id: &str) -> SendSpec {
        SendSpec::SourceToBus {
            id: SendId(id.into()),
            source_id: SourceId(source_id.into()),
            bus_id: BusId(bus_id.into()),
            gain_db: 0.0,
            muted: false,
            enabled: true,
            channel_map: Vec::new(),
        }
    }

    #[test]
    fn sanitizes_vban_stream_names_to_protocol_constraints() {
        fn vban_source(name: Option<&str>) -> SourceSpec {
            SourceSpec {
                kind: SourceKind::Vban,
                endpoint_id: None,
                stream_name: name.map(str::to_string),
                ..source("src-vban", None)
            }
        }
        fn vban_sink(name: Option<&str>) -> SinkSpec {
            SinkSpec {
                kind: SinkKind::Vban,
                endpoint_id: EndpointId("vban".into()),
                stream_name: name.map(str::to_string),
                remote_addr: Some("192.168.1.9:6980".into()),
                ..sink("sink-vban", "vban")
            }
        }

        let mut graph = RouteGraph {
            sources: vec![vban_source(Some("中文主机名"))],
            sinks: vec![vban_sink(Some("DESKTOP-1234567890ABCDEF"))],
            ..RouteGraph::default()
        };
        graph.sanitize_vban_stream_names();

        // 非 ASCII 全部剔除后为空 → 回退 Stream1。
        assert_eq!(graph.sources[0].stream_name.as_deref(), Some("Stream1"));
        // 超长名按字节截断到 16。
        assert_eq!(
            graph.sinks[0].stream_name.as_deref(),
            Some("DESKTOP-12345678")
        );
        // 清洗后通过校验。
        graph.validate().unwrap();
    }

    #[test]
    fn rejects_duplicate_graph_ids_and_endpoints() {
        let duplicate_source = RouteGraph {
            sources: vec![source("a", None), source("a", None)],
            ..RouteGraph::default()
        };
        assert_eq!(
            duplicate_source.validate().unwrap_err(),
            RouteGraphError::DuplicateSource("a".into())
        );

        let duplicate_sink_endpoint = RouteGraph {
            sinks: vec![sink("a", "endpoint"), sink("b", "endpoint")],
            ..RouteGraph::default()
        };
        assert_eq!(
            duplicate_sink_endpoint.validate().unwrap_err(),
            RouteGraphError::DuplicateSinkEndpoint("endpoint".into())
        );

        let duplicate_bus = RouteGraph {
            buses: vec![bus("mix"), bus("mix")],
            ..RouteGraph::default()
        };
        assert_eq!(
            duplicate_bus.validate().unwrap_err(),
            RouteGraphError::DuplicateBus("mix".into())
        );
    }

    #[test]
    fn validates_bus_connections_and_stable_send_ids() {
        let missing_bus = RouteGraph {
            sources: vec![source("source", None)],
            sends: vec![source_to_bus_send("source-mix", "source", "mix")],
            ..RouteGraph::default()
        };
        assert_eq!(
            missing_bus.validate().unwrap_err(),
            RouteGraphError::MissingBus("mix".into())
        );

        let duplicate_send = RouteGraph {
            sources: vec![source("source", None)],
            buses: vec![bus("mix")],
            sends: vec![
                source_to_bus_send("send", "source", "mix"),
                source_to_bus_send("send", "source", "mix"),
            ],
            ..RouteGraph::default()
        };
        assert_eq!(
            duplicate_send.validate().unwrap_err(),
            RouteGraphError::DuplicateSend("send".into())
        );
    }
}
