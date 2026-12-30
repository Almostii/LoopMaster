//! 应用服务层：UI 与音频引擎之间的唯一入口（阶段 C / M1+）。
//!
//! UI 只允许调用本层：`DeviceRepository` / `ProcessRepository` /
//! `RouteEditor` / `EngineService`，以及 `DeviceModel` / `ProcessModel`
//! 视图模型。本层只依赖 audio-core 的模型与 audio-windows 的公开能力，
//! 不暴露 WASAPI 对象、`AudioEngine` worker 或实时线程数据。
//!
//! M1 范围：设备/进程枚举投影、路由编辑（增删 source/sink/send、增益、
//! 静音、启停、通道映射）、引擎命令（`EngineCommand`）、状态/统计事件
//! 订阅（`ServiceEvent`）、手动重连（`request_reconnect`）。
//! M2 范围：配置与预设（`AppConfig`/schema version/原子写入）。

mod command;
mod config;
mod engine;
mod error;
mod event;
mod model;
pub mod network;
mod rebind;
mod route;
pub mod state;
pub mod web_server;

pub use command::EngineCommand;
pub use config::{
    normalize_language, now_unix_secs, AppConfig, ConfigError, NetworkConfig, RoutePreset, UiState,
    CURRENT_SCHEMA_VERSION, DEFAULT_PRESET_ID, DEFAULT_PRESET_NAME,
};
pub use engine::EngineService;
pub use error::ServiceError;
pub use event::{ServiceEvent, ServiceEventReceiver};
pub use loopmaster_audio_core::{
    CompressorConfig, DenoiseConfig, DspNodeTarget, DspProbeChannel, DspProbeFrame, DspProbeTarget,
    DspTelemetrySnapshot, EqBandConfig, EqBandKind, EqConfig, HpfConfig, NodeDspConfig,
    NoiseGateConfig, RouteDspConfig, DSP_EQ_BAND_COUNT,
};
pub use model::{
    DeviceCategory, DeviceCompatibility, DeviceFlow, DeviceFormatSupport, DeviceModel,
    DeviceRepository, DeviceStatus, ProcessModel, ProcessRepository,
};
pub use network::{
    default_device_name, MdnsAdvertiser, MdnsBrowser, MdnsError, NetworkBridge, NetworkBridgeError,
    NetworkDiscovery, NetworkEvent, NodeIdentity, NodeInfo, NodeMeta, VBanReceiveError,
    VBanReceiveStats, VBanReceiver, VBanSendError, VBanSender, VbanSinkBridge, VbanSourceBridge,
    CAPS_VBAN_AUDIO, CAPS_WEBRTC_MONITOR, VBAN_SERVICE_PORT, VBAN_SERVICE_TYPE,
};
pub use rebind::{
    normalize_usb_device_name, rebind_graph_endpoints, should_sync_display_name, RebindReport,
    ReboundEndpoint, ReboundNodeKind,
};
pub use route::{RouteEdit, RouteEditor};
pub use state::{
    local_ipv4_addresses, AppSettings, NodeIdentityBrief, PresetSummary, PresetSwitchHook, StateHub,
};
pub use web_server::{
    auth::{AuthState, DeviceSummary, PairingInfo},
    local_ca_status, tls_dir_for, CaTrustStatus, WebServerConfig, WebServerError, WebServerHandle,
    DEFAULT_METER_HZ, DEFAULT_WEB_PORT,
};
