//! StateHub：应用权威状态单一事实源（Phase 2 Web 控制台前置）。
//!
//! 设计约束（方案 2 §2.1）：
//! - 权威状态（路由编辑器、引擎服务、应用设置、网络身份、发现/桥接句柄）
//!   全部持有在应用服务层；Tauri 壳层与未来的 WebSocket 通道只是投影；
//! - 任何权威状态变更必须使单调递增 [`StateHub::revision`] +1 并通知订阅者；
//!   订阅方检测到 revision 跳变后必须重新拉取全量快照（broadcast 允许慢
//!   消费者丢消息，因此不做事件队列，只保留最新 revision）；
//! - 并发模型沿用 Phase 1 的 `std::sync::Mutex` 细粒度锁：Tauri 命令线程、
//!   后台线程（桥接等待/进程监控）与未来的 Tokio runtime 都只通过短临界区
//!   访问，绝不在 WASAPI 实时线程上触碰本模块。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use loopmaster_audio_core::{BusId, BusSpec, RouteGraph};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use loopmaster_audio_windows::{
    AudioEngineState, DefaultRenderMuteController, MonitorTapEndpoint, WindowsAudioError,
};

use crate::command::EngineCommand;
use crate::config::{
    normalize_language, now_unix_secs, AppConfig, ConfigError, RoutePreset, DEFAULT_PRESET_ID,
    DEFAULT_PRESET_NAME,
};
use crate::engine::EngineService;
use crate::error::ServiceError;
use crate::network::{NetworkBridge, NetworkDiscovery};
use crate::route::{RouteEdit, RouteEditor};
use crate::web_server::{auth::AuthState, WebServerHandle};

/// 预设名称最大字符数。
const MAX_PRESET_NAME_CHARS: usize = 48;

/// 预设 ID 递增序号（避免同一秒创建多个预设撞 ID）。
static PRESET_ID_SEQ: AtomicU64 = AtomicU64::new(1);

/// 供前端 / 远程端展示的轻量预设摘要 DTO。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PresetSummary {
    pub id: String,
    pub name: String,
    pub active: bool,
    pub source_count: usize,
    pub channel_count: usize,
    pub external_count: usize,
    pub send_count: usize,
    pub updated_at_unix: u64,
}

/// 供远程 `/ws` 触发桌面完整预设切换（含设备重绑与引擎重载）的回调钩子。
pub type PresetSwitchHook = Arc<dyn Fn(&str) -> Result<(), ServiceError> + Send + Sync>;

struct PresetStore {
    presets: Vec<RoutePreset>,
    active_id: String,
}

impl PresetStore {
    fn from_config_path(config_path: &Path) -> Self {
        if let Ok(mut config) = AppConfig::load_from(config_path) {
            config.ensure_presets();
            let active_id = config
                .active_preset_id
                .unwrap_or_else(|| DEFAULT_PRESET_ID.into());
            return Self {
                presets: config.presets,
                active_id,
            };
        }
        Self {
            presets: vec![RoutePreset {
                id: DEFAULT_PRESET_ID.into(),
                name: DEFAULT_PRESET_NAME.into(),
                graph: RouteGraph::default(),
                updated_at_unix: now_unix_secs(),
            }],
            active_id: DEFAULT_PRESET_ID.into(),
        }
    }

    fn ensure_valid_active(&mut self) {
        if self.presets.is_empty() {
            self.presets.push(RoutePreset {
                id: DEFAULT_PRESET_ID.into(),
                name: DEFAULT_PRESET_NAME.into(),
                graph: RouteGraph::default(),
                updated_at_unix: now_unix_secs(),
            });
            self.active_id = DEFAULT_PRESET_ID.into();
            return;
        }
        if !self.presets.iter().any(|p| p.id == self.active_id) {
            self.active_id = self.presets[0].id.clone();
        }
    }
}

fn validate_preset_name(raw: &str) -> Result<String, ServiceError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ServiceError::Rejected {
            reason: "预设名称不能为空".into(),
        });
    }
    if trimmed.chars().count() > MAX_PRESET_NAME_CHARS {
        return Err(ServiceError::Rejected {
            reason: format!("预设名称不能超过 {MAX_PRESET_NAME_CHARS} 个字符"),
        });
    }
    Ok(trimmed.to_owned())
}

fn fresh_preset_id() -> String {
    let seq = PRESET_ID_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("preset-{}-{seq}", now_unix_secs())
}

fn starter_blank_graph() -> RouteGraph {
    RouteGraph {
        sources: Vec::new(),
        buses: vec![BusSpec {
            id: BusId("ch-1".into()),
            display_name: "输出通道 1".into(),
        }],
        sinks: Vec::new(),
        sends: Vec::new(),
        dsp: Default::default(),
    }
}

fn preset_summary(preset: &RoutePreset, active_id: &str) -> PresetSummary {
    PresetSummary {
        id: preset.id.clone(),
        name: preset.name.clone(),
        active: preset.id == active_id,
        source_count: preset.graph.sources.len(),
        channel_count: preset.graph.buses.len(),
        external_count: preset.graph.sinks.len(),
        send_count: preset.graph.sends.len(),
        updated_at_unix: preset.updated_at_unix,
    }
}

fn default_language() -> String {
    "auto".into()
}

/// 应用设置 DTO（前端设置页持久化的内容）。
///
/// 从 Tauri 壳层下沉到应用服务层：设置属于权威状态，由 StateHub 持有，
/// 壳层命令只是读写投影。字段与序列化格式向后兼容。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppSettings {
    pub theme: String,
    #[serde(default = "default_language")]
    pub language: String,
    pub start_on_boot: bool,
    pub launch_hidden: bool,
    #[serde(default)]
    pub mute_local_output: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: "light".into(),
            language: default_language(),
            start_on_boot: false,
            launch_hidden: false,
            mute_local_output: false,
        }
    }
}

impl AppSettings {
    /// 从配置文件的 `ui_state` 提取设置，读取失败或文件缺失时回退默认。
    pub fn load_from_config(config_path: &Path) -> Self {
        match AppConfig::load_from(config_path) {
            Ok(config) => Self {
                theme: config.ui_state.theme().to_string(),
                language: config.ui_state.language().to_string(),
                start_on_boot: config.ui_state.start_on_boot,
                launch_hidden: config.ui_state.launch_hidden,
                mute_local_output: config.ui_state.mute_local_output,
            },
            Err(_) => Self::default(),
        }
    }

    /// 将设置合并回现有配置（保留路由图与缺失设备标记）并写盘。
    pub fn save_to_config(&self, config_path: &Path) -> Result<(), ConfigError> {
        let mut config = match AppConfig::load_from(config_path) {
            Ok(config) => config,
            Err(ConfigError::NotFound(_)) => {
                // 尚无配置文件：以空图构造，再由路由保存流程补充图内容。
                AppConfig::new(RouteGraph::default())
            }
            Err(e) => return Err(e),
        };
        config.ui_state.theme = self.theme.clone();
        config.ui_state.language = normalize_language(&self.language).to_string();
        config.ui_state.start_on_boot = self.start_on_boot;
        config.ui_state.launch_hidden = self.launch_hidden;
        config.ui_state.mute_local_output = self.mute_local_output;
        config.save_to(config_path)
    }
}

/// 本机网络身份概要（StateHub 持有的权威身份缓存）。
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NodeIdentityBrief {
    pub node_id: String,
    pub device_name: String,
    pub network_enabled: bool,
    pub web_port: u16,
    /// 本机 IPv4 地址列表（多网卡时多个），便于用户跨机连接时查看。
    #[serde(default)]
    pub addresses: Vec<String>,
}

impl NodeIdentityBrief {
    /// 全空身份（尚未初始化时的占位）。
    pub fn empty() -> Self {
        Self {
            node_id: String::new(),
            device_name: String::new(),
            network_enabled: false,
            web_port: 0,
            addresses: Vec::new(),
        }
    }
}

/// 枚举本机网络接口的 IPv4 地址（排除 loopback 与链路本地地址）。
///
/// 用于设备页展示"本机 IP"、Web 控制台证书 IP SAN 与配对二维码。
/// 排序偏好：**RFC1918 私网地址（10/8、172.16/12、192.168/16）优先**，其余可路由
/// 地址在后；并排除虚拟网卡常用段（198.18/15 的 TUN/代理适配器、100.64/10 的
/// CGNAT），避免配对二维码取到只有本机可达的虚拟网卡地址（真机实测教训：
/// 桌面有 198.18.0.1 虚拟网卡时二维码取到了它，手机连不上）。
pub fn local_ipv4_addresses() -> Vec<String> {
    let addrs = match if_addrs::get_if_addrs() {
        Ok(list) => list,
        Err(_) => return Vec::new(),
    };
    let mut candidates: Vec<(u8, String)> = Vec::new();
    for iface in addrs {
        if let std::net::IpAddr::V4(v4) = iface.ip() {
            // 排除回环、链路本地（169.254/16）、未指定地址。
            if v4.is_loopback() || v4.is_link_local() || v4.is_unspecified() {
                continue;
            }
            let octets = v4.octets();
            // 排除虚拟网卡/代理常用段：198.18/15（TUN）、100.64/10（CGNAT）。
            if (octets[0] == 198 && octets[1] & 0xfe == 18)
                || (octets[0] == 100 && octets[1] & 0xc0 == 0x40)
            {
                continue;
            }
            let text = v4.to_string();
            if !candidates.iter().any(|(_, existing)| *existing == text) {
                let priority = if is_rfc1918(&v4) { 0 } else { 1 };
                candidates.push((priority, text));
            }
        }
    }
    candidates.sort_by_key(|(priority, _)| *priority);
    candidates.into_iter().map(|(_, text)| text).collect()
}

/// 是否为 RFC1918 私有局域网地址。
fn is_rfc1918(v4: &std::net::Ipv4Addr) -> bool {
    let octets = v4.octets();
    octets[0] == 10
        || (octets[0] == 172 && (16..=31).contains(&octets[1]))
        || (octets[0] == 192 && octets[1] == 168)
}

/// 应用权威状态：路由编辑器、引擎服务、设置、网络身份与运行时资源句柄。
///
/// 变更纪律：
/// - 通过 [`StateHub::bump`] 或带 bump 的高层变更方法（`replace_editor` /
///   `insert_engine` / `store_settings` / `store_identity` / `set_discovery` /
///   `set_bridge` / `take_engine` / `take_bridge_recovering`）修改状态；
/// - 组合操作（锁内改字段后再做后续动作）先 drop 守卫再调用 [`StateHub::bump`]。
pub struct StateHub {
    config_path: PathBuf,
    /// 拓扑操作互斥（串行化 start_engine / apply_route_edit / switch_preset 等多步流程）。
    route_operation: Mutex<()>,
    editor: Mutex<RouteEditor>,
    /// 多场景预设权威存储（锁顺序：不与 `editor` 嵌套持有）。
    presets: Mutex<PresetStore>,
    /// 远程 `/ws` 触发桌面壳完整预设切换（重绑 + 持久化 + 引擎重载）的回调。
    preset_switch_hook: Mutex<Option<PresetSwitchHook>>,
    engine: Mutex<Option<EngineService>>,
    settings: Mutex<AppSettings>,
    /// 本机网络身份缓存（首次启动时生成 node_id 并持久化）。
    identity: Mutex<NodeIdentityBrief>,
    /// 后台局域网节点监听服务。
    discovery: Mutex<Option<NetworkDiscovery>>,
    /// VBAN 网络桥接（网络 FIFO 与 UDP 收发对接）。
    bridge: Mutex<Option<NetworkBridge>>,
    /// 内嵌 Web 控制台句柄（随网络开关启停）。
    web: Mutex<Option<WebServerHandle>>,
    /// 监听抽头（MonitorTap）注册表：key = bus_id，由壳层 pump 线程随
    /// 引擎 session 重建写入（Phase 6.3 网页端无线监听）。
    monitor_taps: Mutex<Vec<(loopmaster_audio_core::BusId, MonitorTapEndpoint)>>,
    /// 局域网配对与可信设备（首次配对/长期记住/显式撤销）。
    auth: Arc<AuthState>,
    /// 是否要求配对才能访问控制台（运行时可切换；`/ws` 与设备页共用）。
    require_pairing: Arc<AtomicBool>,
    /// 本机 Windows 默认播放设备静音控制器（引擎运行时按需静音，停机/退出/Drop 自动恢复）。
    local_mute: DefaultRenderMuteController,
    revision: AtomicU64,
    /// revision 变更通知：只保留最新值，订阅者只关心"变了"。
    notify: watch::Sender<u64>,
    /// 常驻 receiver：保证 watch 通道永不关闭（否则全部 receiver 被 drop 后
    /// `send` 会失败且不存储新值，后续订阅者将读到过期 revision）。
    _notify_rx: watch::Receiver<u64>,
}

impl StateHub {
    pub fn new(config_path: PathBuf) -> Self {
        let (notify, notify_rx) = watch::channel(0);
        // 读取持久化的配对要求（默认开放访问）。
        let require_pairing = AppConfig::load_from(&config_path)
            .map(|config| config.network.require_pairing)
            .unwrap_or(false);
        let presets = PresetStore::from_config_path(&config_path);
        Self {
            config_path: config_path.clone(),
            route_operation: Mutex::new(()),
            editor: Mutex::new(RouteEditor::new(RouteGraph::default())),
            presets: Mutex::new(presets),
            preset_switch_hook: Mutex::new(None),
            engine: Mutex::new(None),
            settings: Mutex::new(AppSettings::default()),
            identity: Mutex::new(NodeIdentityBrief::empty()),
            discovery: Mutex::new(None),
            bridge: Mutex::new(None),
            web: Mutex::new(None),
            monitor_taps: Mutex::new(Vec::new()),
            auth: Arc::new(AuthState::new(config_path.clone())),
            require_pairing: Arc::new(AtomicBool::new(require_pairing)),
            local_mute: DefaultRenderMuteController::new(),
            revision: AtomicU64::new(0),
            notify,
            _notify_rx: notify_rx,
        }
    }

    /// 自动保存目标配置文件路径（构造时解析一次）。
    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    // ------------------------------------------------------------------
    // 锁访问（短临界区；中毒时 panic，与既有壳层行为一致）
    // ------------------------------------------------------------------

    /// 拓扑操作互斥哨兵。
    pub fn route_operation(&self) -> MutexGuard<'_, ()> {
        self.route_operation.lock().expect("拓扑操作锁未中毒")
    }

    pub fn editor(&self) -> MutexGuard<'_, RouteEditor> {
        self.editor.lock().expect("路由锁未中毒")
    }

    pub fn engine(&self) -> MutexGuard<'_, Option<EngineService>> {
        self.engine.lock().expect("引擎锁未中毒")
    }

    pub fn settings(&self) -> MutexGuard<'_, AppSettings> {
        self.settings.lock().expect("设置锁未中毒")
    }

    /// 按当前 `mute_local_output` 设置与引擎运行状态同步 Windows 默认播放设备静音。
    pub fn sync_local_output_mute(&self, engine_running: bool) -> Result<bool, WindowsAudioError> {
        let should_mute = engine_running && self.settings().mute_local_output;
        if should_mute {
            self.local_mute.engage()
        } else {
            self.local_mute.restore()?;
            Ok(false)
        }
    }

    /// 立即恢复被本程序接管静音的 Windows 默认播放设备（若未接管或原本已静音则无操作）。
    pub fn restore_local_output_mute(&self) -> Result<(), WindowsAudioError> {
        self.local_mute.restore()
    }

    pub fn identity(&self) -> MutexGuard<'_, NodeIdentityBrief> {
        self.identity.lock().expect("身份锁未中毒")
    }

    pub fn discovery(&self) -> MutexGuard<'_, Option<NetworkDiscovery>> {
        self.discovery.lock().expect("监听锁未中毒")
    }

    pub fn bridge(&self) -> MutexGuard<'_, Option<NetworkBridge>> {
        self.bridge.lock().expect("桥接锁未中毒")
    }

    // ------------------------------------------------------------------
    // state_revision
    // ------------------------------------------------------------------

    /// 当前权威状态版本（单调递增，从 1 开始计第一次变更）。
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// 订阅 revision 变更（watch：从当前最新值起订阅，不重放历史）。
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.notify.subscribe()
    }

    /// 标记权威状态已变化：revision +1 并通知订阅者。
    pub fn bump(&self) {
        let revision = self.revision.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.notify.send(revision);
    }

    // ------------------------------------------------------------------
    // 高层变更入口（自动 bump）
    // ------------------------------------------------------------------

    /// 当前路由草稿快照（权威状态读投影）。
    pub fn route_snapshot(&self) -> RouteGraph {
        self.editor().draft().clone()
    }

    /// 把一次路由编辑应用到权威状态（含运行中引擎的 send 级热更新转发）。
    ///
    /// 语义与壳层 `apply_route_edit` 一致：克隆草稿应用编辑，失败不改状态；
    /// 运行中的引擎收到 send 级热更新后立即生效；成功后整体替换草稿并 bump。
    /// `/ws` 上行控制（子任务 2）走此入口，与桌面 Tauri 命令共用同一事实源。
    pub fn apply_route_edit(&self, edit: RouteEdit) -> Result<(), ServiceError> {
        let _operation = self.route_operation();
        let mut next = self.editor().clone();
        next.apply(edit.clone()).map_err(ServiceError::from)?;
        self.forward_edit_to_engine(&edit)?;
        self.replace_editor(next);
        Ok(())
    }

    /// 把 send 级编辑热更新转发给运行中的引擎；未运行或无匹配时跳过。
    ///
    /// 仅 `SetSendGain` / `SetSendMuted` / `SetSendEnabled` 有热更新命令；
    /// 其余编辑（拓扑变化）在下次启动引擎时生效。
    pub fn forward_edit_to_engine(&self, edit: &RouteEdit) -> Result<(), ServiceError> {
        let command = match edit {
            RouteEdit::SetSendGain { send_id, gain_db } => Some(EngineCommand::SetGain {
                send_id: send_id.clone(),
                gain_db: *gain_db,
            }),
            RouteEdit::SetSendMuted { send_id, muted } => Some(EngineCommand::SetMuted {
                send_id: send_id.clone(),
                muted: *muted,
            }),
            RouteEdit::SetSendEnabled { send_id, enabled } => Some(EngineCommand::SetSendEnabled {
                send_id: send_id.clone(),
                enabled: *enabled,
            }),
            RouteEdit::SetNodeDsp {
                target,
                node_id,
                dsp,
            } => Some(EngineCommand::SetNodeDsp {
                target: *target,
                node_id: node_id.clone(),
                dsp: dsp.clone(),
            }),
            _ => None,
        };
        let Some(command) = command else {
            return Ok(());
        };
        let engine_slot = self.engine();
        let engine = match engine_slot.as_ref() {
            Some(engine) => engine,
            None => return Ok(()), // 引擎尚未创建
        };
        if engine.status().state != AudioEngineState::Running {
            return Ok(()); // 未运行：草稿已更新，下次启动生效
        }
        engine.command(command)?;
        drop(engine_slot);
        // 不在此处提前 bump：调用方 `apply_route_edit` 在 `replace_editor` 时统一 bump，
        // 避免向订阅者先推送一帧携带旧草稿的快照。
        Ok(())
    }

    /// 整体替换路由编辑器（`load_config`、重建编辑图后调用），同步更新当前激活预设的图。
    pub fn replace_editor(&self, editor: RouteEditor) {
        let snapshot = editor.draft().clone();
        *self.editor() = editor;
        let mut store = self.presets.lock().expect("预设锁未中毒");
        store.ensure_valid_active();
        let active_id = store.active_id.clone();
        if let Some(active) = store.presets.iter_mut().find(|p| p.id == active_id) {
            active.graph = snapshot;
            active.updated_at_unix = now_unix_secs();
        }
        drop(store);
        self.bump();
    }

    // ------------------------------------------------------------------
    // 多场景预设管理（权威状态）
    // ------------------------------------------------------------------

    /// 读取全部预设快照与当前激活预设 ID（先用当前编辑器草稿回写激活预设，保证落盘一致）。
    pub fn presets_snapshot(&self) -> (Vec<RoutePreset>, String) {
        let current = self.route_snapshot();
        let mut store = self.presets.lock().expect("预设锁未中毒");
        store.ensure_valid_active();
        let active_id = store.active_id.clone();
        if let Some(active) = store.presets.iter_mut().find(|p| p.id == active_id) {
            active.graph = current;
        }
        (store.presets.clone(), active_id)
    }

    /// 供前端展示的预设摘要列表。
    pub fn preset_summaries(&self) -> Vec<PresetSummary> {
        let (presets, active_id) = self.presets_snapshot();
        presets
            .iter()
            .map(|p| preset_summary(p, &active_id))
            .collect()
    }

    /// 当前激活预设 ID。
    pub fn active_preset_id(&self) -> String {
        let mut store = self.presets.lock().expect("预设锁未中毒");
        store.ensure_valid_active();
        store.active_id.clone()
    }

    /// 按 ID 读取预设路由图副本。
    pub fn preset_graph(&self, id: &str) -> Result<RouteGraph, ServiceError> {
        let (presets, _) = self.presets_snapshot();
        presets
            .into_iter()
            .find(|p| p.id == id)
            .map(|p| p.graph)
            .ok_or_else(|| ServiceError::Rejected {
                reason: format!("预设不存在: {id}"),
            })
    }

    /// 从已加载并执行过 `ensure_presets()` 的配置刷新预设存储（不修改当前编辑器）。
    pub fn load_presets_from_config(&self, config: &AppConfig) {
        let mut cloned = config.clone();
        cloned.ensure_presets();
        let active_id = cloned
            .active_preset_id
            .unwrap_or_else(|| DEFAULT_PRESET_ID.into());
        let mut store = self.presets.lock().expect("预设锁未中毒");
        store.presets = cloned.presets;
        store.active_id = active_id;
        store.ensure_valid_active();
    }

    /// 切换激活预设：先保存旧激活预设草稿，再将编辑器切换到目标预设路由图。
    pub fn select_preset(&self, id: &str) -> Result<RoutePreset, ServiceError> {
        let current = self.route_snapshot();
        let target = {
            let mut store = self.presets.lock().expect("预设锁未中毒");
            store.ensure_valid_active();
            let old_active_id = store.active_id.clone();
            if !store.presets.iter().any(|p| p.id == id) {
                return Err(ServiceError::Rejected {
                    reason: format!("预设不存在: {id}"),
                });
            }
            if let Some(old_active) = store.presets.iter_mut().find(|p| p.id == old_active_id) {
                old_active.graph = current;
                old_active.updated_at_unix = now_unix_secs();
            }
            store.active_id = id.to_owned();
            store
                .presets
                .iter()
                .find(|p| p.id == id)
                .cloned()
                .expect("已确认预设存在")
        };
        *self.editor() = RouteEditor::new(target.graph.clone());
        self.bump();
        Ok(target)
    }

    /// 创建新预设（`from_current=true` 复制当前路由，否则创建带 1 条输出通道的空白预设）。
    pub fn create_preset(
        &self,
        name: String,
        from_current: bool,
    ) -> Result<RoutePreset, ServiceError> {
        let valid_name = validate_preset_name(&name)?;
        let graph = if from_current {
            self.route_snapshot()
        } else {
            starter_blank_graph()
        };
        let preset = RoutePreset {
            id: fresh_preset_id(),
            name: valid_name,
            graph,
            updated_at_unix: now_unix_secs(),
        };
        let mut store = self.presets.lock().expect("预设锁未中毒");
        store.presets.push(preset.clone());
        store.ensure_valid_active();
        drop(store);
        self.bump();
        Ok(preset)
    }

    /// 复制指定预设为新预设。
    pub fn duplicate_preset(
        &self,
        source_id: &str,
        name: Option<String>,
    ) -> Result<RoutePreset, ServiceError> {
        let current = self.route_snapshot();
        let created = {
            let mut store = self.presets.lock().expect("预设锁未中毒");
            store.ensure_valid_active();
            let active_id = store.active_id.clone();
            if let Some(active) = store.presets.iter_mut().find(|p| p.id == active_id) {
                active.graph = current;
            }
            let source = store
                .presets
                .iter()
                .find(|p| p.id == source_id)
                .cloned()
                .ok_or_else(|| ServiceError::Rejected {
                    reason: format!("预设不存在: {source_id}"),
                })?;
            let final_name = match name {
                Some(raw) => validate_preset_name(&raw)?,
                None => {
                    let suffix = " 副本";
                    let max_prefix = MAX_PRESET_NAME_CHARS - suffix.chars().count();
                    let prefix: String = source.name.chars().take(max_prefix).collect();
                    format!("{prefix}{suffix}")
                }
            };
            let preset = RoutePreset {
                id: fresh_preset_id(),
                name: final_name,
                graph: source.graph,
                updated_at_unix: now_unix_secs(),
            };
            store.presets.push(preset.clone());
            preset
        };
        self.bump();
        Ok(created)
    }

    /// 重命名预设。
    pub fn rename_preset(&self, id: &str, name: String) -> Result<RoutePreset, ServiceError> {
        let valid_name = validate_preset_name(&name)?;
        let updated = {
            let mut store = self.presets.lock().expect("预设锁未中毒");
            let preset = store
                .presets
                .iter_mut()
                .find(|p| p.id == id)
                .ok_or_else(|| ServiceError::Rejected {
                    reason: format!("预设不存在: {id}"),
                })?;
            preset.name = valid_name;
            preset.updated_at_unix = now_unix_secs();
            preset.clone()
        };
        self.bump();
        Ok(updated)
    }

    /// 删除预设；至少保留 1 个。若删除的是当前激活预设，自动切换到首项并替换编辑器，返回 `Some(new_active_preset)`。
    pub fn delete_preset(&self, id: &str) -> Result<Option<RoutePreset>, ServiceError> {
        let switched_target = {
            let mut store = self.presets.lock().expect("预设锁未中毒");
            if store.presets.len() <= 1 {
                return Err(ServiceError::Rejected {
                    reason: "至少需要保留一个预设".into(),
                });
            }
            let Some(pos) = store.presets.iter().position(|p| p.id == id) else {
                return Err(ServiceError::Rejected {
                    reason: format!("预设不存在: {id}"),
                });
            };
            let was_active = store.active_id == id;
            store.presets.remove(pos);
            if was_active {
                let target = store.presets[0].clone();
                store.active_id = target.id.clone();
                Some(target)
            } else {
                None
            }
        };
        if let Some(ref target) = switched_target {
            *self.editor() = RouteEditor::new(target.graph.clone());
        }
        self.bump();
        Ok(switched_target)
    }

    /// 注册远程 `/ws` `switch_preset` 回调钩子（由桌面壳在 `setup()` 中绑定）。
    pub fn set_preset_switch_hook(&self, hook: PresetSwitchHook) {
        *self
            .preset_switch_hook
            .lock()
            .expect("预设切换钩子锁未中毒") = Some(hook);
    }

    /// 读取当前已注册的预设切换钩子。
    pub fn preset_switch_hook(&self) -> Option<PresetSwitchHook> {
        self.preset_switch_hook
            .lock()
            .expect("预设切换钩子锁未中毒")
            .clone()
    }

    /// 插入新创建的引擎服务（惰性创建首次成功时调用）。
    pub fn insert_engine(&self, service: EngineService) {
        *self.engine() = Some(service);
        self.bump();
    }

    /// 取出并清空引擎服务槽位（重启引擎丢弃旧实例时调用）。
    pub fn take_engine(&self) -> Option<EngineService> {
        let taken = self.engine().take();
        if taken.is_some() {
            self.bump();
        }
        taken
    }

    /// 存储设置快照（`update_settings` 成功落盘后调用）。
    pub fn store_settings(&self, settings: AppSettings) {
        *self.settings() = settings;
        self.bump();
    }

    /// 存储本机网络身份快照。
    pub fn store_identity(&self, identity: NodeIdentityBrief) {
        *self.identity() = identity;
        self.bump();
    }

    /// 设置局域网监听服务槽位。
    pub fn set_discovery(&self, discovery: Option<NetworkDiscovery>) {
        *self.discovery() = discovery;
        self.bump();
    }

    /// 设置 VBAN 桥接句柄。
    pub fn set_bridge(&self, bridge: Option<NetworkBridge>) {
        *self.bridge() = bridge;
        self.bump();
    }

    /// 取出 VBAN 桥接（幂等停止路径）。
    ///
    /// 锁中毒时不 panic（异常路径下崩溃进程比安全释放桥接更糟），直接取
    /// 中毒内部数据；与既有壳层 `stop_network_bridge` 的防御行为一致。
    pub fn take_bridge_recovering(&self) -> Option<NetworkBridge> {
        let taken = match self.bridge.lock() {
            Ok(mut slot) => slot.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        if taken.is_some() {
            self.bump();
        }
        taken
    }

    /// 内嵌 Web 控制台句柄访问（启停由壳层网络开关驱动）。
    pub fn web(&self) -> MutexGuard<'_, Option<WebServerHandle>> {
        self.web.lock().expect("Web 服务锁未中毒")
    }

    /// 存储内嵌 Web 控制台句柄。
    pub fn set_web(&self, web: Option<WebServerHandle>) {
        *self.web() = web;
        self.bump();
    }

    /// 替换监听抽头注册表（壳层 monitor-tap pump 随引擎 session 重建调用）。
    ///
    /// 仅当可监听的 bus 列表实际发生变化时 `bump()`，避免引擎停机期间每 200ms
    /// 空清刷屏，同时确保引擎启停后已连接的远程端即时收到 `monitor_available` 更新。
    pub fn set_monitor_taps(&self, taps: Vec<(loopmaster_audio_core::BusId, MonitorTapEndpoint)>) {
        let mut slot = self.monitor_taps.lock().unwrap_or_else(|p| p.into_inner());
        let changed = slot.len() != taps.len()
            || slot
                .iter()
                .zip(taps.iter())
                .any(|((a, _), (b, _))| a.0 != b.0);
        let old = std::mem::replace(&mut *slot, taps);
        drop(slot);
        // 标记被替换/清空的旧抽头已关闭，使绑在旧 session 上的监听编码任务及时退出。
        for (_, tap) in old {
            tap.close();
        }
        if changed {
            self.bump();
        }
    }

    /// 清空监听抽头（引擎停止）。
    pub fn clear_monitor_taps(&self) {
        self.set_monitor_taps(Vec::new());
    }

    /// 当前监听抽头快照。
    pub fn monitor_taps(&self) -> Vec<(loopmaster_audio_core::BusId, MonitorTapEndpoint)> {
        self.monitor_taps.lock().expect("监听抽头锁未中毒").clone()
    }

    /// 按 bus id 取监听抽头端点。
    pub fn monitor_tap(&self, bus_id: &str) -> Option<MonitorTapEndpoint> {
        self.monitor_taps()
            .into_iter()
            .find(|(bus, _)| bus.0 == bus_id)
            .map(|(_, endpoint)| endpoint)
    }

    /// 局域网配对与可信设备状态（首次配对/长期记住/显式撤销）。
    pub fn auth(&self) -> &Arc<AuthState> {
        &self.auth
    }

    /// 是否要求配对才能访问控制台（动态开关，`/ws` 每请求实时读取）。
    pub fn require_pairing(&self) -> bool {
        self.require_pairing.load(Ordering::Relaxed)
    }

    /// 共享的"要求配对"开关（供 `/ws` 处理器与设备页实时读取/切换）。
    pub fn require_pairing_flag(&self) -> Arc<AtomicBool> {
        self.require_pairing.clone()
    }

    /// 切换"要求配对"并持久化到配置。
    pub fn set_require_pairing(&self, enabled: bool) -> Result<(), ConfigError> {
        self.require_pairing.store(enabled, Ordering::Relaxed);
        let mut config = match AppConfig::load_from(&self.config_path) {
            Ok(config) => config,
            Err(ConfigError::NotFound(_)) => AppConfig::new(RouteGraph::default()),
            Err(error) => return Err(error),
        };
        config.network.require_pairing = enabled;
        config.save_to(&self.config_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_config_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "loopmaster-statehub-{tag}-{}-{:?}.json",
            std::process::id(),
            std::thread::current().id()
        ))
    }

    #[test]
    fn revision_is_monotonic_and_notifies_subscribers() {
        let hub = StateHub::new(temp_config_path("revision"));
        let mut rx = hub.subscribe();
        assert_eq!(hub.revision(), 0);
        assert_eq!(*rx.borrow(), 0);

        hub.bump();
        hub.bump();
        assert_eq!(hub.revision(), 2);
        assert_eq!(*rx.borrow_and_update(), 2);
    }

    #[test]
    fn settings_round_trip_through_config_file() {
        let path = temp_config_path("settings");
        let settings = AppSettings {
            theme: "dark".into(),
            language: "ja".into(),
            start_on_boot: true,
            launch_hidden: false,
            mute_local_output: true,
        };
        settings.save_to_config(&path).unwrap();
        let loaded = AppSettings::load_from_config(&path);
        assert_eq!(loaded, settings);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn settings_language_defaults_and_normalizes_invalid_values() {
        let path = temp_config_path("settings-lang");
        let invalid = AppSettings {
            theme: "light".into(),
            language: "xx-INVALID".into(),
            start_on_boot: false,
            launch_hidden: false,
            mute_local_output: false,
        };
        invalid.save_to_config(&path).unwrap();
        let loaded = AppSettings::load_from_config(&path);
        assert_eq!(loaded.language, "auto");

        for (raw, expected) in [("zh-CN", "zh-CN"), ("en", "en"), ("ja", "ja")] {
            let s = AppSettings {
                language: raw.into(),
                ..AppSettings::default()
            };
            s.save_to_config(&path).unwrap();
            assert_eq!(AppSettings::load_from_config(&path).language, expected);
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn settings_save_creates_missing_config_file() {
        let path = temp_config_path("settings-missing");
        let _ = std::fs::remove_file(&path);
        AppSettings::default()
            .save_to_config(&path)
            .expect("缺失配置文件时以空图构造并写盘");
        assert!(path.exists());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn high_level_mutations_bump_revision() {
        let hub = StateHub::new(temp_config_path("mutations"));
        hub.store_settings(AppSettings::default());
        hub.store_identity(NodeIdentityBrief::empty());
        hub.set_discovery(None);
        hub.set_bridge(None);
        assert!(hub.take_bridge_recovering().is_none());
        assert!(hub.take_engine().is_none());
        assert!(hub.revision() >= 4);
        assert_eq!(*hub.subscribe().borrow(), hub.revision());
    }

    #[test]
    fn local_ipv4_addresses_are_unique_and_valid() {
        for address in local_ipv4_addresses() {
            address.parse::<std::net::Ipv4Addr>().unwrap();
        }
    }

    #[test]
    fn preset_crud_sync_and_last_delete_guard() {
        let hub = StateHub::new(temp_config_path("presets-crud"));
        let initial = hub.preset_summaries();
        assert_eq!(initial.len(), 1);
        assert!(initial[0].active);
        let default_id = initial[0].id.clone();

        // 最后一个预设禁止删除
        assert!(hub.delete_preset(&default_id).is_err());

        // 新建空白预设（含 1 个默认输出通道）
        let blank = hub.create_preset("  会议办公  ".into(), false).unwrap();
        assert_eq!(blank.name, "会议办公");
        assert_eq!(blank.graph.buses.len(), 1);

        // 重命名并复制
        let renamed = hub.rename_preset(&blank.id, "直播推流".into()).unwrap();
        assert_eq!(renamed.name, "直播推流");
        assert!(hub.rename_preset(&blank.id, "   ".into()).is_err());
        let dup = hub.duplicate_preset(&blank.id, None).unwrap();
        assert_eq!(dup.name, "直播推流 副本");

        // 切换预设并编辑，确认激活预设自动同步当前路由图
        hub.select_preset(&blank.id).unwrap();
        assert_eq!(hub.active_preset_id(), blank.id);
        hub.apply_route_edit(RouteEdit::AddBus(BusSpec {
            id: BusId("ch-2".into()),
            display_name: "输出通道 2".into(),
        }))
        .unwrap();
        assert_eq!(hub.preset_graph(&blank.id).unwrap().buses.len(), 2);
        assert_eq!(hub.preset_graph(&default_id).unwrap().buses.len(), 0);

        // 删除激活预设自动回退到剩余首项，且不把已删预设的路由覆盖到新激活预设
        let next = hub.delete_preset(&blank.id).unwrap();
        assert_eq!(
            next.as_ref().map(|p| p.id.as_str()),
            Some(default_id.as_str())
        );
        assert_eq!(hub.active_preset_id(), default_id);
        assert_eq!(hub.route_snapshot().buses.len(), 0);
        assert_eq!(hub.preset_graph(&default_id).unwrap().buses.len(), 0);
        assert_eq!(hub.preset_summaries().len(), 2);
    }
}
