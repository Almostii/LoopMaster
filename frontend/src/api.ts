import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AppSettings,
  DeviceBrief,
  DspNodeTarget,
  DspTelemetrySnapshot,
  EngineStateBrief,
  EngineStatsEvent,
  NetworkNodeBrief,
  NodeDspConfig,
  NodeIdentityBrief,
  NodeRemovedEvent,
  NodeResolvedEvent,
  PresetSummary,
  PresetSwitchReport,
  ProcessBrief,
  ReboundDeviceItem,
  RouteProfileSnapshot,
} from "./types";
import { isTauriRuntime } from "./runtime";

const emptyRoute: RouteProfileSnapshot = {
  sources: [],
  output_channels: [],
  external_outputs: [],
  sends: [],
};

const emptySettings: AppSettings = {
  theme: "light",
  language: "auto",
  start_on_boot: false,
  launch_hidden: false,
  mute_local_output: false,
};

const emptyEngineStats: EngineStatsEvent = {
  capture_packets: 0,
  captured_frames: 0,
  rendered_frames: 0,
  render_writes: 0,
  fifo_overflows: 0,
  fifo_underflows: 0,
  discontinuities: 0,
  reconnect_attempts: 0,
  captured_peak: 0,
  send_peaks: {},
};

function unavailableInBrowser(): Error {
  return new Error("当前页面未运行在 LoopMaster 桌面壳中");
}

// ---------- 只读命令 ----------

export function listDevices(): Promise<DeviceBrief[]> {
  if (!isTauriRuntime) return Promise.resolve([]);
  return invoke<DeviceBrief[]>("list_devices");
}

export function listAudioProcesses(): Promise<ProcessBrief[]> {
  if (!isTauriRuntime) return Promise.resolve([]);
  return invoke<ProcessBrief[]>("list_audio_processes");
}

const emptyIdentity: NodeIdentityBrief = {
  node_id: "",
  device_name: "",
  network_enabled: false,
  web_port: 0,
};

/** 返回本机网络身份（node_id/device_name/network_enabled/web_port）。 */
export function getNodeIdentity(): Promise<NodeIdentityBrief> {
  if (!isTauriRuntime) return Promise.resolve(emptyIdentity);
  return invoke<NodeIdentityBrief>("get_node_identity");
}

/** 开启/关闭网络功能，返回更新后的本机身份。 */
export function setNetworkEnabled(enabled: boolean): Promise<NodeIdentityBrief> {
  if (!isTauriRuntime) return Promise.resolve(emptyIdentity);
  return invoke<NodeIdentityBrief>("set_network_enabled", { enabled });
}

/** 返回当前局域网发现的 VBAN 节点列表快照。 */
export function getNetworkNodes(): Promise<NetworkNodeBrief[]> {
  if (!isTauriRuntime) return Promise.resolve([]);
  return invoke<NetworkNodeBrief[]>("get_network_nodes");
}

export interface FirewallCheckResult {
  port_available: boolean;
  /** 三条规则（VBAN UDP + Web TCP + 监听媒体 WebRTC UDP）是否都已存在。 */
  rule_exists: boolean;
  /** VBAN（UDP 6980）入站规则是否存在。 */
  vban_rule_exists: boolean;
  /** Web 控制台（TCP）入站规则是否存在。 */
  web_rule_exists: boolean;
  /** 监听媒体（WebRTC，程序级 UDP）入站规则是否存在。 */
  webrtc_rule_exists: boolean;
  checked: boolean;
  message: string;
}

/** 浏览器直开时的防火墙状态占位（不检测）。 */
const emptyFirewallResult: FirewallCheckResult = {
  port_available: true,
  rule_exists: true,
  vban_rule_exists: true,
  web_rule_exists: true,
  webrtc_rule_exists: true,
  checked: false,
  message: "",
};

/** 检测网络功能所需的防火墙放行情况（VBAN UDP 6980 + Web 控制台 TCP + 监听媒体 UDP）。 */
export function checkNetworkFirewall(): Promise<FirewallCheckResult> {
  if (!isTauriRuntime) {
    return Promise.resolve(emptyFirewallResult);
  }
  return invoke<FirewallCheckResult>("check_network_firewall");
}

/**
 * 自动放行 VBAN（UDP）与 Web 控制台（TCP）入站防火墙（提权，一次 UAC）。
 *
 * 幂等：规则已存在时不触发 UAC；规则校验失败时 reject，错误信息含可复制的
 * 手动 netsh 命令。
 */
export function enableNetworkFirewall(): Promise<FirewallCheckResult> {
  if (!isTauriRuntime) {
    return Promise.resolve(emptyFirewallResult);
  }
  return invoke<FirewallCheckResult>("enable_network_firewall");
}

export interface CaTrustStatus {
  /** 本机（当前用户受信任根证书存储）是否已信任该根证书。 */
  installed: boolean;
  /** 状态是否成功检测（Windows 且 PowerShell 可用）。 */
  checked: boolean;
  /** CA 证书文件路径（供 Firefox 等场景手动导入）。 */
  ca_path: string | null;
  message: string;
}

/** 查询本机根证书信任状态（只读）。 */
export function getLocalCaStatus(): Promise<CaTrustStatus> {
  if (!isTauriRuntime) {
    return Promise.resolve({
      installed: false,
      checked: false,
      ca_path: null,
      message: "",
    });
  }
  return invoke<CaTrustStatus>("get_local_ca_status");
}

/**
 * 把本机根证书安装到当前用户的受信任根证书存储（无需管理员）。
 *
 * 安装后 Chrome / Edge 访问 https://<本机IP>:<端口> 不再告警；
 * Firefox 不读 Windows 证书存储，需要手动导入或在 about:config 打开
 * security.enterprise_roots.enabled。
 */
export function installLocalCa(): Promise<CaTrustStatus> {
  if (!isTauriRuntime) {
    return Promise.resolve({
      installed: false,
      checked: false,
      ca_path: null,
      message: "",
    });
  }
  return invoke<CaTrustStatus>("install_local_ca");
}

/** 从当前用户的受信任根证书存储中移除 LoopMaster 根证书。 */
export function removeLocalCa(): Promise<CaTrustStatus> {
  if (!isTauriRuntime) {
    return Promise.resolve({
      installed: false,
      checked: false,
      ca_path: null,
      message: "",
    });
  }
  return invoke<CaTrustStatus>("remove_local_ca");
}

export interface PairingInfo {
  secret: string;
  pin: string;
  expires_in_secs: number;
}

export interface TrustedDevice {
  id: string;
  name: string;
  permission: string;
  last_seen_unix: number;
}

/** 开启配对窗口（5 分钟），返回 secret/PIN 供桌面渲染二维码。 */
export function startPairing(): Promise<PairingInfo> {
  if (!isTauriRuntime) {
    return Promise.resolve({ secret: "", pin: "", expires_in_secs: 0 });
  }
  return invoke<PairingInfo>("start_pairing");
}

/** 关闭配对窗口。 */
export function stopPairing(): Promise<void> {
  if (!isTauriRuntime) return Promise.resolve();
  return invoke<void>("stop_pairing");
}

/** 当前配对窗口状态（未开启/已过期返回 null）。 */
export function getPairingStatus(): Promise<PairingInfo | null> {
  if (!isTauriRuntime) return Promise.resolve(null);
  return invoke<PairingInfo | null>("get_pairing_status");
}

/** 已信任设备列表。 */
export function listTrustedDevices(): Promise<TrustedDevice[]> {
  if (!isTauriRuntime) return Promise.resolve([]);
  return invoke<TrustedDevice[]>("list_trusted_devices");
}

/** 忘记单个可信设备（立即关闭其连接）。 */
export function forgetDevice(deviceId: string): Promise<void> {
  if (!isTauriRuntime) return Promise.resolve();
  return invoke<void>("forget_device", { deviceId });
}

/** 重置全部局域网信任。 */
export function resetTrust(): Promise<void> {
  if (!isTauriRuntime) return Promise.resolve();
  return invoke<void>("reset_trust");
}

/** 是否要求配对才能访问控制台（默认 false：局域网内设备直接访问）。 */
export function getPairingRequired(): Promise<boolean> {
  if (!isTauriRuntime) return Promise.resolve(false);
  return invoke<boolean>("get_pairing_required");
}

/** 切换"要求配对"（动态生效并持久化）。 */
export function setPairingRequired(enabled: boolean): Promise<void> {
  if (!isTauriRuntime) return Promise.resolve();
  return invoke<void>("set_pairing_required", { enabled });
}

/** 手动添加一个 VBAN 网络节点（mDNS 不可用时的回退）。 */
export function addManualVbanNode(params: {
  name: string;
  address: string;
  port: number;
  stream_name: string;
  sample_rate?: number;
  channels?: number;
}): Promise<NetworkNodeBrief> {
  if (!isTauriRuntime) {
    return Promise.reject(unavailableInBrowser());
  }
  return invoke<NetworkNodeBrief>("add_manual_vban_node", {
    name: params.name,
    address: params.address,
    port: params.port,
    streamName: params.stream_name,
    sampleRate: params.sample_rate,
    channels: params.channels,
  });
}

/** 返回进程可执行文件图标的 PNG data URI；无图标或平台不支持时返回 null。 */
export function processIconDataUri(executablePath: string): Promise<string | null> {
  if (!isTauriRuntime) return Promise.resolve(null);
  return invoke<string | null>("process_icon_data_uri", {
    executablePath,
  });
}

export function getRouteSnapshot(): Promise<RouteProfileSnapshot> {
  if (!isTauriRuntime) return Promise.resolve(emptyRoute);
  return invoke<RouteProfileSnapshot>("get_route_snapshot");
}

export function getEngineState(): Promise<EngineStateBrief> {
  if (!isTauriRuntime) {
    return Promise.resolve({ state: "stopped", running: false, failed: false, last_error: null });
  }
  return invoke<EngineStateBrief>("get_engine_state");
}

/** 返回当前应用版本号（如 "0.1.0"）。 */
export function getAppVersion(): Promise<string> {
  if (!isTauriRuntime) return Promise.resolve("1.0.0");
  return invoke<string>("get_app_version");
}

export interface LatestRelease {
  /** 最新版本标签（如 "v1.2.1"）。 */
  latest: string;
  /** 对应的 Releases 页面地址。 */
  page: string;
}

/**
 * 探测 GitHub 公开仓库最新版本（经 Releases 页 302 跳转，不走 API 无限额）。
 * 仅桌面壳可用；网络错误 / 限流时 reject 用户可读信息。
 */
export function checkLatestRelease(): Promise<LatestRelease> {
  if (!isTauriRuntime) return Promise.reject(unavailableInBrowser());
  return invoke<LatestRelease>("check_latest_release");
}

/** 返回当前引擎统计快照；引擎尚未创建或页面直开时返回零值。 */
export function getEngineStats(): Promise<EngineStatsEvent> {
  if (!isTauriRuntime) return Promise.resolve(emptyEngineStats);
  return invoke<EngineStatsEvent>("get_engine_stats");
}

// ---------- 写命令 ----------

export function startEngine(): Promise<void> {
  if (!isTauriRuntime) return Promise.reject(unavailableInBrowser());
  return invoke("start_engine");
}

export function stopEngine(): Promise<void> {
  if (!isTauriRuntime) return Promise.reject(unavailableInBrowser());
  return invoke("stop_engine");
}

export function requestReconnect(): Promise<void> {
  if (!isTauriRuntime) return Promise.reject(unavailableInBrowser());
  return invoke("request_reconnect");
}

// 路由编辑请求体（部分字段可选，按 op 决定使用哪些）
export interface RouteEditRequest {
  op: string;
  id?: string;
  kind?: string;
  display_name?: string;
  device_name?: string;
  endpoint_id?: string | null;
  process_id?: number | null;
  executable_path?: string | null;
  /** VBAN 源/目标的流名（kind === "vban" 时使用）。 */
  stream_name?: string | null;
  /** VBAN 目标的远端地址（ip:port）。 */
  remote_addr?: string | null;
  source_id?: string;
  output_channel_id?: string;
  external_output_id?: string;
  send_id?: string;
  enabled?: boolean;
  muted?: boolean;
  gain_db?: number;
  channel_map?: [number, number][];
  target?: DspNodeTarget;
  dsp?: NodeDspConfig;
  old_source_id?: string;
  new_source_id?: string;
}

export function applyRouteEdit(request: RouteEditRequest): Promise<void> {
  if (!isTauriRuntime) return Promise.reject(unavailableInBrowser());
  return invoke("apply_route_edit", { request });
}

const emptyDspTelemetry: DspTelemetrySnapshot = {
  active: false,
  spectrum_pre_db: [],
  spectrum_post_db: [],
  frames: [],
};

/** 锁定或清除当前 DSP 弹窗观测的单节点实时遥测探针。 */
export function setDspProbe(
  target: DspNodeTarget | null,
  nodeId?: string,
): Promise<void> {
  if (!isTauriRuntime) return Promise.resolve();
  return invoke("set_dsp_probe", {
    target,
    nodeId: target ? nodeId ?? null : null,
  });
}

/** 轮询当前 DSP 弹窗观测节点的最新频谱与标量遥测帧。 */
export function pollDspTelemetry(): Promise<DspTelemetrySnapshot> {
  if (!isTauriRuntime) return Promise.resolve(emptyDspTelemetry);
  return invoke<DspTelemetrySnapshot>("poll_dsp_telemetry");
}

// ---------- 配置持久化 ----------

/** 保存当前路由配置到本地配置文件（原子写入）。 */
export function saveConfig(): Promise<void> {
  if (!isTauriRuntime) return Promise.resolve();
  return invoke("save_config");
}

/**
 * 从本地配置文件加载路由，替换当前编辑草稿。
 * 返回 true 表示已加载配置，false 表示文件不存在（需建立默认拓扑）。
 */
export function loadConfig(): Promise<boolean> {
  if (!isTauriRuntime) return Promise.resolve(false);
  return invoke<boolean>("load_config");
}

// ---------- 应用设置 ----------

/** 读取当前应用设置（主题/开机自启/启动隐藏）。 */
export function getSettings(): Promise<AppSettings> {
  if (!isTauriRuntime) return Promise.resolve(emptySettings);
  return invoke<AppSettings>("get_settings");
}

/**
 * 更新应用设置并持久化。未提供的字段保持不变。
 * @returns 更新后的完整设置。
 */
export function updateSettings(patch: {
  theme?: string;
  language?: string;
  start_on_boot?: boolean;
  launch_hidden?: boolean;
  mute_local_output?: boolean;
}): Promise<AppSettings> {
  if (!isTauriRuntime) return Promise.resolve(emptySettings);
  return invoke<AppSettings>("update_settings", {
    theme: patch.theme,
    language: patch.language,
    startOnBoot: patch.start_on_boot,
    launchHidden: patch.launch_hidden,
    muteLocalOutput: patch.mute_local_output,
  });
}

// ---------- 事件订阅 ----------

export function onEngineStateChanged(
  handler: (payload: { state: string; running: boolean }) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime) return Promise.resolve(() => {});
  return listen<{ state: string; running: boolean }>(
    "engine-state-changed",
    (e) => handler(e.payload),
  );
}

export function onEngineStatsChanged(
  handler: (payload: EngineStatsEvent) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime) return Promise.resolve(() => {});
  return listen<EngineStatsEvent>("engine-stats-changed", (e) =>
    handler(e.payload),
  );
}

export function onDeviceLost(handler: (endpointId: string) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime) return Promise.resolve(() => {});
  return listen<{ endpoint_id: string }>("device-lost", (e) =>
    handler(e.payload.endpoint_id),
  );
}

export function onDeviceRestored(
  handler: (endpointId: string) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime) return Promise.resolve(() => {});
  return listen<{ endpoint_id: string }>("device-restored", (e) =>
    handler(e.payload.endpoint_id),
  );
}

export function onNodeResolved(
  handler: (node: NetworkNodeBrief) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime) return Promise.resolve(() => {});
  return listen<NodeResolvedEvent>("node-resolved", (e) => handler(e.payload.node));
}

export function onNodeRemoved(
  handler: (nodeId: string) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime) return Promise.resolve(() => {});
  return listen<NodeRemovedEvent>("node-removed", (e) =>
    handler(e.payload.node_id),
  );
}

/** 进程声源自动重连事件：ProcessLoopback 声源已按可执行路径重新绑定到新 PID。 */
export function onProcessRestored(
  handler: (sourceId: string, processId: number) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime) return Promise.resolve(() => {});
  return listen<{ source_id: string; process_id: number }>("process-restored", (e) =>
    handler(e.payload.source_id, e.payload.process_id),
  );
}

/** 权威状态 revision 变化事件（含远程 Web 控制台等外部修改）。 */
export function onStateRevisionChanged(
  handler: (revision: number) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime) return Promise.resolve(() => {});
  return listen<{ revision: number }>("state-revision-changed", (e) =>
    handler(e.payload.revision),
  );
}

/** 读取全部场景预设摘要。 */
export function listPresets(): Promise<PresetSummary[]> {
  if (!isTauriRuntime) return Promise.resolve([]);
  return invoke<PresetSummary[]>("list_presets");
}

/** 切换当前激活的场景预设（运行中会自动尝试安全重载引擎）。 */
export function switchPreset(presetId: string): Promise<PresetSwitchReport> {
  if (!isTauriRuntime) return Promise.reject(unavailableInBrowser());
  return invoke<PresetSwitchReport>("switch_preset", { presetId });
}

/** 创建新场景预设（复制当前路由或新建空白预设）。 */
export function createPreset(
  name: string,
  fromCurrent: boolean,
  activate: boolean,
): Promise<PresetSwitchReport> {
  if (!isTauriRuntime) return Promise.reject(unavailableInBrowser());
  return invoke<PresetSwitchReport>("create_preset", {
    name,
    fromCurrent,
    activate,
  });
}

/** 复制指定预设为新预设。 */
export function duplicatePreset(
  sourceId: string,
  name: string | null,
  activate: boolean,
): Promise<PresetSwitchReport> {
  if (!isTauriRuntime) return Promise.reject(unavailableInBrowser());
  return invoke<PresetSwitchReport>("duplicate_preset", {
    sourceId,
    name,
    activate,
  });
}

/** 重命名场景预设。 */
export function renamePreset(
  presetId: string,
  name: string,
): Promise<PresetSummary[]> {
  if (!isTauriRuntime) return Promise.reject(unavailableInBrowser());
  return invoke<PresetSummary[]>("rename_preset", { presetId, name });
}

/** 删除场景预设（至少保留 1 个）。 */
export function deletePreset(presetId: string): Promise<PresetSwitchReport> {
  if (!isTauriRuntime) return Promise.reject(unavailableInBrowser());
  return invoke<PresetSwitchReport>("delete_preset", { presetId });
}

/** 硬件音频端点自动重绑事件：驱动重启后重建 GUID 时，已按安全唯一匹配更新为新 endpoint。 */
export function onDevicesRebound(
  handler: (items: ReboundDeviceItem[]) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime) return Promise.resolve(() => {});
  return listen<{ items: ReboundDeviceItem[] }>("devices-rebound", (e) =>
    handler(e.payload.items ?? []),
  );
}
