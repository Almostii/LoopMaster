import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import "./App.css";
import ChannelCard from "./components/ChannelCard";
import Column, { PlusIcon } from "./components/Column";
import DspModal from "./components/DspModal";
import MonitorCard from "./components/MonitorCard";
import PickerMenu, { type PickerGroup } from "./components/PickerMenu";
import SourceCard from "./components/SourceCard";
import TitleBar from "./components/TitleBar";
import Sidebar, { type SidebarItem } from "./components/Sidebar";
import SettingsView from "./components/SettingsView";
import DeviceView from "./components/DeviceView";
import PresetBar from "./components/PresetBar";
import PresetsView from "./components/PresetsView";
import AddManualVbanNodeDialog from "./components/AddManualVbanNodeDialog";
import WireLayer from "./components/WireLayer";
import { computeWires, isExternalEnabled, isSourceEnabled, sanitizeVbanStreamName } from "./lib";
import { useLoopMaster } from "./useLoopMaster";
import { listAudioProcesses, processIconDataUri } from "./api";
import { I18nProvider } from "./i18n";
import type { DspNodeTarget, NodeDspConfig } from "./types";
import { isTauriRuntime } from "./runtime";
import {
  deviceAvailabilityLabel,
  isDeviceSelectable,
  sourceKindForDevice,
} from "./deviceRouting";

// 设备分组通用图标（进程使用真实应用图标）
function MicIcon() {
  return (
    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3Z" />
      <path d="M19 10v2a7 7 0 0 1-14 0v-2" />
      <line x1="12" y1="19" x2="12" y2="22" />
      <line x1="8" y1="22" x2="16" y2="22" />
    </svg>
  );
}
function LoopbackIcon() {
  return (
    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8" />
      <path d="M3 3v5h5" />
      <path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16" />
      <path d="M16 21h5v-5" />
    </svg>
  );
}
function VirtualIcon() {
  return (
    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <rect x="2" y="3" width="20" height="14" rx="2" ry="2" />
      <line x1="8" y1="21" x2="16" y2="21" />
      <line x1="12" y1="17" x2="12" y2="21" />
    </svg>
  );
}
function NetworkIcon() {
  return (
    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <circle cx="12" cy="5" r="2.5" />
      <circle cx="5" cy="19" r="2.5" />
      <circle cx="19" cy="19" r="2.5" />
      <line x1="10.5" y1="6.5" x2="6.5" y2="16.5" />
      <line x1="13.5" y1="6.5" x2="17.5" y2="16.5" />
      <line x1="7" y1="19" x2="17" y2="19" />
    </svg>
  );
}

/**
 * 从进程名提取用于设备匹配的核心关键词。
 * 例："WOMicClient" -> "womic"，"Discord" -> "discord"。
 *
 * 处理策略：
 * 1. 去掉 .exe / Client / App / Service 等无意义后缀
 * 2. 按大写边界/空格/下划线/连字符分词
 * 3. 拼接剩余词（小写、去空格）作为核心
 */
function processCore(processName: string): string {
  const base = processName.replace(/\.exe$/i, "");
  const parts = base.split(/(?=[A-Z])|[\s_\-]+/).filter(Boolean);
  const meaningful = parts
    .map((p) => p.toLowerCase())
    .filter((p) => !PROCESS_STOP_WORDS.has(p));
  return meaningful.join("");
}

const PROCESS_STOP_WORDS = new Set([
  "client", "app", "application", "service", "control", "agent", "launcher", "exe",
]);
const DEVICE_STOP_WORDS = new Set([
  "device", "麦克风", "input", "virtual", "audio", "capture",
]);

/**
 * 判断某进程是否可能对应某个输入设备（用于"无音频时建议改用设备捕获"）。
 * 例：进程 "WOMicClient" 与设备 "WO Mic Device" 应匹配。
 */
function deviceMatchesProcess(device: { name: string }, processName: string): boolean {
  const core = processCore(processName);
  if (core.length < 3) return false;
  const devNorm = device.name
    .toLowerCase()
    .replace(/\.exe$/i, "")
    .split(/[\s_\-]+/)
    .filter((w) => w && !DEVICE_STOP_WORDS.has(w))
    .join("");
  if (devNorm.includes(core)) return true;
  if (core.includes(devNorm) && devNorm.length >= 3) return true;
  return false;
}



function App() {
  const {
    captureDevices,
    renderDevices,
    processes,
    networkNodes,
    route,
    engineState,
    notice,
    presets,
    presetBusy,
    settings,
    locale,
    t,
    loadSettings,
    updateSettings,
    doSwitchPreset,
    doCreatePreset,
    doDuplicatePreset,
    doRenamePreset,
    doDeletePreset,
    nodeMeter,
    sourceSendIds,
    externalSendIds,
    channelSendIds,
    setNotice,
    refreshProcesses,
    refreshDevices,
    doStartEngine,
    doStopEngine,
    addSourceFromProcess,
    addSourceFromDevice,
    addVbanSource,
    switchProcessSourceToDevice,
    rebindSourceDevice,
    rebindExternalOutputDevice,
    addOutputChannel,
    addExternalOutput,
    addVbanExternalOutput,
    addManualNode,
    removeSource,
    removeOutputChannel,
    removeExternalOutput,
    addSend,
    addSendToOutput,
    removeSend,
    setSendEnabled,
    setSendMuted,
    setSendGain,
    setNodeDsp,
    setSendChannelMap,
    renameSource,
    renameOutputChannel,
    renameExternalOutput,
  } = useLoopMaster();

  const svgRef = useRef<SVGSVGElement | null>(null);
  const routeRef = useRef(route);
  routeRef.current = route;
  const [selectedWireId, setSelectedWireId] = useState<string | null>(null);
  const [selectedCard, setSelectedCard] = useState<
    { type: "source" | "channel" | "external"; id: string } | null
  >(null);
  const [dspTarget, setDspTarget] = useState<
    { target: DspNodeTarget; id: string } | null
  >(null);
  // 进程可执行路径 -> 图标 data URI 缓存，打开来源 Picker 时按需加载。
  // 不用 PID 作 key，因为进程重启后 PID 会变化。
  const [procIconMap, setProcIconMap] = useState<Record<string, string | null>>({});
  const procIconMapRef = useRef(procIconMap);
  procIconMapRef.current = procIconMap;
  const iconReqSeqRef = useRef(0);
  // 侧边栏状态 (默认收起, 向窗口内弹出, 不遮挡 sources)
  const [sidebarCollapsed, setSidebarCollapsed] = useState(true);
  const [activeView, setActiveView] = useState<string>("router");
  // 手动添加网络节点对话框显隐。
  const [manualDialogOpen, setManualDialogOpen] = useState(false);
  // 窗口最大化状态：用于在最大化时移除外层 1px 窗口边框并切换还原图标。
  const [isMaximized, setIsMaximized] = useState(false);
  // Toast 悬停暂停自动消失（无可见倒计时，结束后直接消失）。
  const [toastHovered, setToastHovered] = useState(false);

  useEffect(() => {
    if (!notice) {
      setToastHovered(false);
      return;
    }
    if (toastHovered) return;
    const durationMs = notice.kind === "error" ? 5000 : 3000;
    const timer = window.setTimeout(() => {
      setNotice(null);
    }, durationMs);
    return () => window.clearTimeout(timer);
  }, [notice, toastHovered, setNotice]);

  useEffect(() => {
    if (!isTauriRuntime) return;
    let active = true;
    let unlisten: (() => void) | null = null;
    const appWindow = getCurrentWindow();

    const syncMaximized = async () => {
      try {
        const next = await appWindow.isMaximized();
        if (active) setIsMaximized(next);
      } catch {
        /* 忽略非桌面壳或窗口销毁瞬间的查询失败 */
      }
    };

    void syncMaximized();
    void appWindow
      .onResized(() => {
        void syncMaximized();
      })
      .then((fn) => {
        if (!active) {
          fn();
          return;
        }
        unlisten = fn;
      })
      .catch(() => {});

    return () => {
      active = false;
      if (unlisten) unlisten();
    };
  }, []);

  // 检测「进程回环可能更适合改用设备捕获」的音源。
  // 场景：某些软件（如 WO Mic）的控制进程本身不产生音频，真正的声音在
  // 同名的虚拟麦克风设备里。只要进程名匹配到某个输入设备，就给出"改用设备"提示。
  const switchableProcessSources = useMemo(() => {
    const map = new Map<string, { sourceId: string; candidates: typeof captureDevices }>();
    for (const s of route.sources) {
      if (s.kind !== "process_loopback") continue;
      const candidates = captureDevices.filter(
        (d) => isDeviceSelectable(d) && deviceMatchesProcess(d, s.display_name),
      );
      if (candidates.length > 0) {
        map.set(s.id, { sourceId: s.id, candidates });
      }
    }
    return map;
  }, [route.sources, captureDevices]);

  // 应用启动时加载持久化的设置
  useEffect(() => {
    void loadSettings();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // 主题全局生效：挂载在 App 层，避免重启后默认路由页恒为浅色、必须进入设置页才切换。
  useEffect(() => {
    document.documentElement.setAttribute("data-theme", settings.theme);
  }, [settings.theme]);

  // 切离路由工作区时清空选中状态，避免残留选中项。
  useEffect(() => {
    if (activeView !== "router") {
      setSelectedCard(null);
      setSelectedWireId(null);
    }
  }, [activeView]);

  // 应用启动/路由变化时，为已存在的进程来源补齐图标。
  // 依赖加入 executable_path，保证进程重连/PID 变化后也会重新加载。
  useEffect(() => {
    const hasProcessSource = route.sources.some((s) => s.executable_path);
    if (hasProcessSource) {
      void loadProcessIcons();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [route.sources.map((s) => `${s.id}:${s.executable_path ?? ""}`).join(",")]);

  // 当活跃的音频进程列表出现新进程（如 firefox 开始播放）时，也补一下图标。
  useEffect(() => {
    const hasProcPath = processes.some((p) => p.executable_path);
    if (hasProcPath) {
      void loadProcessIcons();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [processes.map((p) => p.executable_path).join(",")]);

  const wires = useMemo(() => computeWires(route), [route]);

  // 侧边栏菜单：移除未实现的“首页”占位项，仅保留可用功能视图。
  const sidebarTopItems: SidebarItem[] = useMemo(
    () => [
      {
        key: "router",
        label: t("nav.router"),
        icon: (
          <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
            <circle cx="6" cy="6" r="2.5" />
            <circle cx="18" cy="6" r="2.5" />
            <circle cx="12" cy="18" r="2.5" />
            <path d="M8.2 7.5l3 9" />
            <path d="M15.8 7.5l-3 9" />
            <path d="M8 6h8" />
          </svg>
        ),
      },
      {
        key: "presets",
        label: t("nav.presets"),
        icon: (
          <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
            <polygon points="12 2 2 7 12 12 22 7 12 2" />
            <polyline points="2 17 12 22 22 17" />
            <polyline points="2 12 12 17 22 12" />
          </svg>
        ),
      },
      {
        key: "devices",
        label: t("nav.devices"),
        icon: (
          <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
            <rect x="3" y="5" width="18" height="12" rx="2" />
            <line x1="8" y1="21" x2="16" y2="21" />
            <line x1="12" y1="17" x2="12" y2="21" />
          </svg>
        ),
      },
    ],
    [t],
  );
  const sidebarBottomItems: SidebarItem[] = useMemo(
    () => [
      {
        key: "settings",
        label: t("nav.settings"),
        icon: (
          <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
            <circle cx="12" cy="12" r="3" />
            <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.01a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51h.01a1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.01a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" />
          </svg>
        ),
      },
    ],
    [t],
  );

  // "网络节点 (VBAN)" 分组：自动发现节点 + 底部"手动添加"入口。
  const networkNodePickerGroup: PickerGroup = {
    title: t("picker.groupVban"),
    options: [
      ...(networkNodes.length === 0
        ? [
            {
              value: "__vban_empty__",
              label: t("picker.vbanEmpty"),
              disabled: true,
            },
          ]
        : networkNodes.map((node) => ({
            value: `vban:${node.node_id}`,
            label: node.name || node.node_id.slice(0, 8),
            hint: node.addresses[0]
              ? `${node.addresses[0]}:${node.port}`
              : t("picker.vbanNoIp"),
            disabled: node.addresses.length === 0,
            icon: <NetworkIcon />,
          }))),
      {
        value: "__vban_manual__",
        label: t("picker.vbanManual"),
        icon: <NetworkIcon />,
      },
    ],
  };

  // category 只用于展示分组，真正的 source 类型由 endpoint 的 flow 决定：
  // capture endpoint 走 DeviceCapture，render endpoint 才能走 DeviceLoopback。
  const sourceGroups = [
    {
      title: t("picker.groupProcess"),
      options: processes.map((p) => ({
        value: `proc:${p.pid}`,
        label: p.name.replace(/\.exe$/i, ""),
        icon: procIconMap[p.executable_path ?? ""] ? (
          <img className="dropdown-item-icon-img" src={procIconMap[p.executable_path ?? ""]!} alt="" />
        ) : undefined,
      })),
    },
    {
      title: t("picker.groupMic"),
      options: captureDevices
        .filter((d) => d.category === "input_mic")
        .map((d) => ({
          value: `device:${d.id}`,
          label: d.name,
          hint: deviceAvailabilityLabel(d, locale),
          disabled: !isDeviceSelectable(d),
          icon: <MicIcon />,
        })),
    },
    {
      title: t("picker.groupCaptureLoopback"),
      options: captureDevices
        .filter((d) => d.category === "input_loopback")
        .map((d) => ({
          value: `device:${d.id}`,
          label: d.name,
          hint: deviceAvailabilityLabel(d, locale),
          disabled: !isDeviceSelectable(d),
          icon: <LoopbackIcon />,
        })),
    },
    {
      title: t("picker.groupVirtual"),
      options: captureDevices
        .filter((d) => d.category === "input_virtual")
        .map((d) => ({
          value: `device:${d.id}`,
          label: d.name,
          hint: deviceAvailabilityLabel(d, locale),
          disabled: !isDeviceSelectable(d),
          icon: <VirtualIcon />,
        })),
    },
    {
      title: t("picker.groupRenderLoopback"),
      options: renderDevices.map((d) => ({
        value: `device:${d.id}`,
        label: d.name,
        hint: deviceAvailabilityLabel(d, locale),
        disabled: !isDeviceSelectable(d),
        icon: <LoopbackIcon />,
      })),
    },
    networkNodePickerGroup,
  ];

  const hardwareSourceRebindGroups: PickerGroup[] = [
    {
      title: t("picker.groupMic"),
      options: captureDevices
        .filter((d) => d.category === "input_mic")
        .map((d) => ({
          value: d.id,
          label: d.name,
          hint: deviceAvailabilityLabel(d, locale),
          disabled: !isDeviceSelectable(d),
          icon: <MicIcon />,
        })),
    },
    {
      title: t("picker.groupCaptureLoopback"),
      options: captureDevices
        .filter((d) => d.category === "input_loopback")
        .map((d) => ({
          value: d.id,
          label: d.name,
          hint: deviceAvailabilityLabel(d, locale),
          disabled: !isDeviceSelectable(d),
          icon: <LoopbackIcon />,
        })),
    },
    {
      title: t("picker.groupVirtual"),
      options: captureDevices
        .filter((d) => d.category === "input_virtual")
        .map((d) => ({
          value: d.id,
          label: d.name,
          hint: deviceAvailabilityLabel(d, locale),
          disabled: !isDeviceSelectable(d),
          icon: <VirtualIcon />,
        })),
    },
    {
      title: t("picker.groupRenderLoopback"),
      options: renderDevices.map((d) => ({
        value: d.id,
        label: d.name,
        hint: deviceAvailabilityLabel(d, locale),
        disabled: !isDeviceSelectable(d),
        icon: <LoopbackIcon />,
      })),
    },
  ];

  const hardwareExternalRebindGroups: PickerGroup[] = [
    {
      title: t("picker.groupExternal"),
      options: renderDevices.map((d) => ({
        value: d.id,
        label: d.name,
        hint: deviceAvailabilityLabel(d, locale),
        disabled: !isDeviceSelectable(d),
      })),
    },
  ];

  const externalGroups: PickerGroup[] = [
    ...hardwareExternalRebindGroups,
    networkNodePickerGroup,
  ];

  const deviceById = useMemo(() => {
    const m = new Map<string, (typeof renderDevices)[number]>();
    for (const d of renderDevices) m.set(d.id, d);
    return m;
  }, [renderDevices]);

  const sourceDeviceById = useMemo(() => {
    const m = new Map<string, (typeof captureDevices)[number]>();
    for (const d of captureDevices) m.set(d.id, d);
    for (const d of renderDevices) m.set(d.id, d);
    return m;
  }, [captureDevices, renderDevices]);

  // ---------- 连线交互 ----------

  function handleToggleEngine(running: boolean) {
    if (running) void doStartEngine();
    else void doStopEngine();
  }

  const handleConnect = useCallback(
    (fromSocketId: string, toSocketId: string) => {
      const current = routeRef.current;
      let from: { kind: "source" | "output" | "external"; id: string; side: "in" | "out" } | null = null;
      let to: { kind: "source" | "output" | "external"; id: string; side: "in" | "out" } | null = null;
      for (const s of current.sources) {
        if (s.id === fromSocketId) from = { kind: "source", id: s.id, side: "out" };
        if (s.id === toSocketId) to = { kind: "source", id: s.id, side: "out" };
      }
      for (const ch of current.output_channels) {
        if (fromSocketId === `${ch.id}-in`) from = { kind: "output", id: ch.id, side: "in" };
        if (fromSocketId === `${ch.id}-out`) from = { kind: "output", id: ch.id, side: "out" };
        if (toSocketId === `${ch.id}-in`) to = { kind: "output", id: ch.id, side: "in" };
        if (toSocketId === `${ch.id}-out`) to = { kind: "output", id: ch.id, side: "out" };
      }
      for (const ext of current.external_outputs) {
        if (fromSocketId === `${ext.id}-in`) from = { kind: "external", id: ext.id, side: "in" };
        if (toSocketId === `${ext.id}-in`) to = { kind: "external", id: ext.id, side: "in" };
      }
      if (!from || !to) return;
      // 音源右插孔 → 输出通道左插孔
      if (from.kind === "source" && to.kind === "output") {
        void addSend(from.id, to.id);
        return;
      }
      // 输出通道右插孔 → 外部输出左插孔
      if (from.kind === "output" && to.kind === "external") {
        void addSendToOutput(from.id, to.id);
        return;
      }
    },
    [addSend, addSendToOutput],
  );

  /** 点击连线选中 */
  const handleWireClick = useCallback((wireId: string) => {
    setSelectedWireId(wireId);
    setSelectedCard(null);
  }, []);

  function handleDeleteWire() {
    if (!selectedWireId) return;
    // wire id 格式：<sendId>-s2c / <sendId>-c2e / <sendId>-s2e
    const sendId = selectedWireId.replace(/-(s2c|c2e|s2e)$/, "");
    void removeSend(sendId);
    setSelectedWireId(null);
  }

  function handleDeleteSelectedCard() {
    if (!selectedCard) return;
    if (selectedCard.type === "source") {
      void removeSource(selectedCard.id);
    } else if (selectedCard.type === "channel") {
      void removeOutputChannel(selectedCard.id);
    } else {
      void removeExternalOutput(selectedCard.id);
    }
    setSelectedCard(null);
  }

  function handleCanvasClick() {
    setSelectedWireId(null);
    setSelectedCard(null);
  }

  /** 键盘 Delete 删除当前选中项（在重命名输入框等可编辑元素聚焦时跳过，
   * 让 Delete/Backspace 走正常的字符编辑；否则在重命名时按一下就删整张卡片）。 */
  useEffect(() => {
    if (activeView !== "router") return;
    function onKeyDown(e: KeyboardEvent) {
      const target = e.target as HTMLElement | null;
      if (target) {
        const tag = target.tagName;
        if (tag === "INPUT" || tag === "TEXTAREA" || target.isContentEditable) {
          return;
        }
      }
      if (e.key === "Delete" || e.key === "Backspace") {
        if (selectedCard) {
          handleDeleteSelectedCard();
        } else if (selectedWireId) {
          handleDeleteWire();
        }
      }
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [activeView, selectedCard, selectedWireId]);

  /** 切换音源开关：对该音源所有 send 统一 enabled */
  async function handleToggleSource(sourceId: string, on: boolean) {
    const sends = route.sends.filter((s) => s.source === sourceId);
    if (sends.length === 0) {
      setNotice({ text: t("notice.wireSourceFirst"), kind: "info" });
      return;
    }
    await Promise.all(sends.map((s) => setSendEnabled(s.id, on)));
  }

  /** 切换外部输出开关 */
  async function handleToggleExternal(externalId: string, on: boolean) {
    const sends = route.sends.filter((s) => s.external_output === externalId);
    if (sends.length === 0) {
      setNotice({ text: t("notice.wireMonitorFirst"), kind: "info" });
      return;
    }
    await Promise.all(sends.map((s) => setSendEnabled(s.id, on)));
  }

  function handleSelectSource(value: string) {
    if (value === "__vban_manual__") {
      setManualDialogOpen(true);
      return;
    }
    const sepIdx = value.indexOf(":");
    if (sepIdx < 0) return;
    const kind = value.slice(0, sepIdx);
    const id = value.slice(sepIdx + 1);
    if (kind === "proc") {
      const pid = Number(id);
      const process = processes.find((p) => p.pid === pid);
      if (process) void addSourceFromProcess(process);
    } else if (kind === "device") {
      const device = [...captureDevices, ...renderDevices].find((d) => d.id === id);
      if (device && isDeviceSelectable(device)) {
        void addSourceFromDevice(device, sourceKindForDevice(device));
      }
    } else if (kind === "vban") {
      const node = networkNodes.find((n) => n.node_id === id);
      if (node) {
        // 最小可行：接收流名默认取节点名清洗后的结果（VBAN 流名须 1..=16 字节可打印 ASCII）。
        void addVbanSource(
          node.name || node.node_id.slice(0, 8),
          sanitizeVbanStreamName(node.name),
        );
      }
    }
  }

  function handleSelectExternal(value: string) {
    if (value === "__vban_manual__") {
      setManualDialogOpen(true);
      return;
    }
    if (value.startsWith("vban:")) {
      const nodeId = value.slice("vban:".length);
      const node = networkNodes.find((n) => n.node_id === nodeId);
      if (node && node.addresses[0]) {
        // 发送流名同样经清洗；remote_addr 用节点首个 IPv4 地址 + VBAN 端口。
        void addVbanExternalOutput(
          node.name || node.node_id.slice(0, 8),
          sanitizeVbanStreamName(node.name),
          `${node.addresses[0]}:${node.port}`,
        );
      }
      return;
    }
    const device = renderDevices.find((d) => d.id === value);
    if (device) void addExternalOutput(device);
  }

  /** 为进程并行加载应用图标（data URI），供 Picker 和 SourceCard 使用。
   *  仅拉取缓存中尚不存在的路径，并通过请求代次防并发乱序覆盖，增量合并结果。 */
  async function loadProcessIcons() {
    const seq = ++iconReqSeqRef.current;
    try {
      const procs = await listAudioProcesses();
      if (seq !== iconReqSeqRef.current) return;
      const procPaths = procs
        .filter((p) => p.executable_path)
        .map((p) => p.executable_path!);
      const sourcePaths = route.sources
        .filter((s) => s.executable_path)
        .map((s) => s.executable_path!);
      const cached = procIconMapRef.current;
      const missingPaths = Array.from(new Set([...procPaths, ...sourcePaths])).filter(
        (path) => !(path in cached),
      );
      if (missingPaths.length === 0) return;
      const entries = await Promise.all(
        missingPaths.map(async (path) => {
          const uri = await processIconDataUri(path);
          return [path, uri] as const;
        }),
      );
      if (seq !== iconReqSeqRef.current) return;
      const patch = Object.fromEntries(entries);
      setProcIconMap((prev) => ({ ...prev, ...patch }));
    } catch {
      /* 图标加载失败不影响主流程 */
    }
  }

  async function handleToggleMuteLocalOutput(nextMuted: boolean) {
    const updated = await updateSettings({ mute_local_output: nextMuted });
    if (!updated) return;
    if (nextMuted) {
      setNotice({
        text: t(
          engineState.running
            ? "notice.localMuteEnabledActive"
            : "notice.localMuteEnabledArmed",
        ),
        kind: "ok",
      });
    } else {
      setNotice({
        text: t(
          engineState.running
            ? "notice.localMuteDisabledRestored"
            : "notice.localMuteDisabled",
        ),
        kind: "info",
      });
    }
  }

  return (
    <I18nProvider preference={settings.language} locale={locale}>
    <div className={`app-container mode-stereo ${isMaximized ? "is-maximized" : ""}`}>
      <TitleBar
        engineState={engineState}
        onToggleEngine={handleToggleEngine}
        muteLocalOutput={settings.mute_local_output}
        onToggleMuteLocalOutput={(v) => void handleToggleMuteLocalOutput(v)}
        onToggleSidebar={() => setSidebarCollapsed((v) => !v)}
        sidebarCollapsed={sidebarCollapsed}
        isMaximized={isMaximized}
      />

      {notice && (
        <div
          className={`toast-msg show toast-${notice.kind}`}
          onMouseEnter={() => setToastHovered(true)}
          onMouseLeave={() => setToastHovered(false)}
          onClick={() => setNotice(null)}
        >
          {notice.text}
        </div>
      )}

      <div className="app-main">
        <Sidebar
          collapsed={sidebarCollapsed}
          activeKey={activeView}
          onSelect={setActiveView}
          topItems={sidebarTopItems}
          bottomItems={sidebarBottomItems}
        />

        {activeView === "settings" ? (
          <SettingsView
            settings={settings}
            onChange={(patch) => void updateSettings(patch)}
          />
        ) : activeView === "presets" ? (
          <PresetsView
            presets={presets}
            busy={presetBusy}
            onSwitch={(id) => {
              setSelectedCard(null);
              setSelectedWireId(null);
              void doSwitchPreset(id);
            }}
            onCreate={(name, fromCurrent, activate) =>
              void doCreatePreset(name, fromCurrent, activate)
            }
            onDuplicate={(sourceId) => void doDuplicatePreset(sourceId)}
            onRename={(id, name) => void doRenamePreset(id, name)}
            onDelete={(id) => void doDeletePreset(id)}
          />
        ) : activeView === "devices" ? (
          <DeviceView />
        ) : activeView === "router" ? (
          <div className="router-canvas-wrap">
        <PresetBar
          presets={presets}
          busy={presetBusy}
          onSwitch={(id) => {
            setSelectedCard(null);
            setSelectedWireId(null);
            void doSwitchPreset(id);
          }}
          onCreate={(name, fromCurrent, activate) =>
            void doCreatePreset(name, fromCurrent, activate)
          }
          onManage={() => setActiveView("presets")}
        />
        <div className="topology-viewport" id="topology-viewport" onClick={handleCanvasClick}>
          <WireLayer
            svgRef={svgRef}
            wires={wires}
            onConnect={handleConnect}
            onWireClick={handleWireClick}
            selectedWireId={selectedWireId}
          />

          <div className="topology-grid">
            {/* 音源列 */}
            <Column
              title={t("router.sourcesTitle")}
              subtitle={t("router.sourcesCount", { count: route.sources.length })}
              addTitle={t("router.addSource")}
              addNode={
                <PickerMenu
                  title={t("picker.sourceMenuTitle")}
                  trigger={
                    <button
                      type="button"
                      className="btn-add-node"
                      title={t("router.addSource")}
                      aria-label={t("router.addSource")}
                    >
                      <PlusIcon />
                    </button>
                  }
                  groups={sourceGroups}
                  onSelect={handleSelectSource}
                  onOpen={() => {
                    void refreshProcesses();
                    void refreshDevices();
                    void loadProcessIcons();
                  }}
                />
              }
            >
              {route.sources.length === 0 ? (
                <div className="empty-card">{t("router.emptySources")}</div>
              ) : (
                route.sources.map((s) => {
                  const [ml, mr] = nodeMeter(sourceSendIds(s.id));
                  return (
                  <SourceCard
                    key={s.id}
                    source={s}
                    device={s.endpoint_id ? sourceDeviceById.get(s.endpoint_id) : undefined}
                    route={route}
                    meterL={ml}
                    meterR={mr}
                    icon={s.executable_path ? procIconMap[s.executable_path] : undefined}
                    isOn={isSourceEnabled(route, s.id)}
                    isSelected={selectedCard?.type === "source" && selectedCard.id === s.id}
                    silentHint={switchableProcessSources.get(s.id)?.candidates ?? null}
                    rebindGroups={hardwareSourceRebindGroups}
                    onSwitchToDevice={(device) => void switchProcessSourceToDevice(s.id, device)}
                    onRebindDevice={(deviceId) => {
                      const target = sourceDeviceById.get(deviceId);
                      if (target && isDeviceSelectable(target)) {
                        void rebindSourceDevice(s.id, target, sourceKindForDevice(target));
                      }
                    }}
                    onOpenRebind={() => void refreshDevices()}
                    onToggle={handleToggleSource}
                    onSetGain={(sendId, g) => void setSendGain(sendId, g)}
                    onSetMuted={(sendId, m) => void setSendMuted(sendId, m)}
                    onSetChannelMap={(sendId, map) => void setSendChannelMap(sendId, map)}
                    onRename={(id, name) => void renameSource(id, name)}
                    onOpenDsp={() => setDspTarget({ target: "source", id: s.id })}
                    onSelect={() => setSelectedCard({ type: "source", id: s.id })}
                  />
                  );
                })
              )}
            </Column>

            {/* 输出通道列 */}
            <Column
              title={t("router.channelsTitle")}
              subtitle={t("router.channelsCount", { count: route.output_channels.length })}
              addTitle={t("router.addChannel")}
              onAdd={() => void addOutputChannel()}
            >
              {route.output_channels.length === 0 ? (
                <div className="empty-card">{t("router.emptyChannels")}</div>
              ) : (
                route.output_channels.map((ch) => {
                  const [ml, mr] = nodeMeter(channelSendIds(ch.id));
                  return (
                  <ChannelCard
                    key={ch.id}
                    channel={ch}
                    meterL={ml}
                    meterR={mr}
                    isSelected={selectedCard?.type === "channel" && selectedCard.id === ch.id}
                    onRemove={(id) => void removeOutputChannel(id)}
                    onRename={(id, name) => void renameOutputChannel(id, name)}
                    onOpenDsp={() => setDspTarget({ target: "bus", id: ch.id })}
                    onSelect={() => setSelectedCard({ type: "channel", id: ch.id })}
                  />
                  );
                })
              )}
            </Column>

            {/* 外部输出列 */}
            <Column
              title={t("router.monitorsTitle")}
              subtitle={t("router.monitorsCount", { count: route.external_outputs.length })}
              addTitle={t("router.addMonitor")}
              addNode={
                <PickerMenu
                  title={t("picker.monitorMenuTitle")}
                  trigger={
                    <button
                      type="button"
                      className="btn-add-node"
                      title={t("router.addMonitor")}
                      aria-label={t("router.addMonitor")}
                    >
                      <PlusIcon />
                    </button>
                  }
                  groups={externalGroups}
                  onSelect={handleSelectExternal}
                  onOpen={() => void refreshDevices()}
                />
              }
            >
              {route.external_outputs.length === 0 ? (
                <div className="empty-card">{t("router.emptyMonitors")}</div>
              ) : (
                route.external_outputs.map((ext) => {
                  const [ml, mr] = nodeMeter(externalSendIds(ext.id));
                  return (
                  <MonitorCard
                    key={ext.id}
                    external={ext}
                    device={deviceById.get(ext.endpoint_id)}
                    route={route}
                    meterL={ml}
                    meterR={mr}
                    isOn={isExternalEnabled(route, ext.id)}
                    isSelected={selectedCard?.type === "external" && selectedCard.id === ext.id}
                    rebindGroups={hardwareExternalRebindGroups}
                    onRebindDevice={(deviceId) => {
                      const target = deviceById.get(deviceId);
                      if (target && isDeviceSelectable(target)) {
                        void rebindExternalOutputDevice(ext.id, target);
                      }
                    }}
                    onOpenRebind={() => void refreshDevices()}
                    onToggle={handleToggleExternal}
                    onSetGain={(sendId, g) => void setSendGain(sendId, g)}
                    onSetMuted={(sendId, muted) => void setSendMuted(sendId, muted)}
                    onSetChannelMap={(sendId, map) => void setSendChannelMap(sendId, map)}
                    onRename={(id, name) => void renameExternalOutput(id, name)}
                    onOpenDsp={() => setDspTarget({ target: "sink", id: ext.id })}
                    onSelect={() => setSelectedCard({ type: "external", id: ext.id })}
                  />
                  );
                })
              )}
            </Column>
          </div>
        </div>

        <footer className="canvas-footer">
          <div className="footer-left">
            <button
              className="btn-secondary"
              disabled={!selectedWireId && !selectedCard}
              onClick={() => {
                if (selectedCard) handleDeleteSelectedCard();
                else if (selectedWireId) handleDeleteWire();
              }}
              title={t("router.deleteSelectedTitle")}
            >
              <svg
                width="14"
                height="14"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth="2"
              >
                <polyline points="3 6 5 6 21 6" />
                <path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6m3 0V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2" />
              </svg>
              <span>{t("router.deleteSelected")}</span>
            </button>
          </div>
          <div className="footer-right">
            <span className="footer-hint">{t("router.footerHint")}</span>
          </div>
        </footer>
      </div>
        ) : (
          <div className="router-canvas-wrap placeholder-view">
            <div className="placeholder-view-inner">
              <div className="placeholder-view-title">
                {sidebarTopItems.find((i) => i.key === activeView)?.label
                  ?? t("common.unknownPage")}
              </div>
              <div className="placeholder-view-hint">
                {t("common.placeholderHint")}
              </div>
            </div>
          </div>
        )}
      </div>

      {/* 手动添加网络节点对话框（mDNS 不可用时的回退） */}
      <AddManualVbanNodeDialog
        open={manualDialogOpen}
        onClose={() => setManualDialogOpen(false)}
        onSubmit={(params) => void addManualNode(params)}
      />

      {/* 节点原生轻量 DSP 弹窗（0 ms 效果链 + 可选 +10 ms AI 语音降噪） */}
      {(() => {
        if (!dspTarget) return null;
        const found: { name: string; dsp?: NodeDspConfig } | null = (() => {
          if (dspTarget.target === "source") {
            const s = route.sources.find((item) => item.id === dspTarget.id);
            return s ? { name: s.display_name, dsp: s.dsp } : null;
          }
          if (dspTarget.target === "bus") {
            const b = route.output_channels.find((item) => item.id === dspTarget.id);
            return b ? { name: b.display_name, dsp: b.dsp } : null;
          }
          const ext = route.external_outputs.find((item) => item.id === dspTarget.id);
          return ext ? { name: ext.display_name, dsp: ext.dsp } : null;
        })();
        if (!found) return null;
        return (
          <DspModal
            target={dspTarget.target}
            nodeId={dspTarget.id}
            nodeName={found.name}
            engineRunning={engineState.running}
            config={found.dsp}
            onChange={(next, options) =>
              setNodeDsp(dspTarget.target, dspTarget.id, next, options)
            }
            onClose={() => setDspTarget(null)}
          />
        );
      })()}
    </div>
    </I18nProvider>
  );
}

export default App;
