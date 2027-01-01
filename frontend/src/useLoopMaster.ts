import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  addManualVbanNode,
  applyRouteEdit,
  createPreset,
  deletePreset,
  duplicatePreset,
  getEngineState,
  getNetworkNodes,
  getNodeIdentity,
  getRouteSnapshot,
  getSettings,
  listAudioProcesses,
  listDevices,
  listPresets,
  loadConfig,
  onDeviceLost,
  onDeviceRestored,
  onDevicesRebound,
  onEngineStateChanged,
  onEngineStatsChanged,
  onNodeRemoved,
  onNodeResolved,
  onProcessRestored,
  onStateRevisionChanged,
  renamePreset,
  requestReconnect,
  saveConfig,
  startEngine,
  stopEngine,
  switchPreset,
  updateSettings as apiUpdateSettings,
  type RouteEditRequest,
} from "./api";
import { formatError, freshId } from "./lib";
import {
  translate,
  useResolvedLocale,
  type TranslateFn,
} from "./i18n";
import type {
  AppSettings,
  DeviceBrief,
  DspNodeTarget,
  EngineStateBrief,
  EngineStatsEvent,
  NetworkNodeBrief,
  NodeDspConfig,
  PresetSummary,
  PresetSwitchReport,
  ProcessBrief,
  RouteProfileSnapshot,
} from "./types";

export interface Notice {
  kind: "ok" | "error" | "info";
  text: string;
}

export function useLoopMaster() {
  const [captureDevices, setCaptureDevices] = useState<DeviceBrief[]>([]);
  const [renderDevices, setRenderDevices] = useState<DeviceBrief[]>([]);
  const [processes, setProcesses] = useState<ProcessBrief[]>([]);
  const [networkNodes, setNetworkNodes] = useState<NetworkNodeBrief[]>([]);
  const [route, setRoute] = useState<RouteProfileSnapshot>({
    sources: [],
    output_channels: [],
    external_outputs: [],
    sends: [],
  });
  const [engineState, setEngineState] = useState<EngineStateBrief>({
    state: "stopped",
    running: false,
    failed: false,
    last_error: null,
  });
  const [stats, setStats] = useState<EngineStatsEvent | null>(null);
  const [notice, setNotice] = useState<Notice | null>(null);
  const [loading, setLoading] = useState(false);
  const [presets, setPresets] = useState<PresetSummary[]>([]);
  const [presetBusy, setPresetBusy] = useState(false);
  const [settings, setSettings] = useState<AppSettings>({
    theme: "light",
    language: "auto",
    start_on_boot: false,
    launch_hidden: false,
    mute_local_output: false,
  });

  const locale = useResolvedLocale(settings.language);
  const t = useCallback<TranslateFn>(
    (key, vars) => translate(locale, key, vars),
    [locale],
  );
  const tRef = useRef(t);
  tRef.current = t;

  const busyRef = useRef(false);
  const routeFetchSeqRef = useRef(0);
  const saveTimerRef = useRef<number | null>(null);
  const engineStateRef = useRef(engineState);
  engineStateRef.current = engineState;
  // 本机节点 ID：用于从发现的局域网节点中排除本机自身（本机 Advertiser 的
  // mDNS 广播也会被本机 Browser 收到，会把自己误报为"其他电脑"）。
  const localNodeIdRef = useRef("");

  const showNotice = useCallback((text: string, kind: Notice["kind"] = "ok") => {
    setNotice({ text, kind });
  }, []);

  // ---------- 只读刷新 ----------

  const refreshDevices = useCallback(async () => {
    try {
      const devices = await listDevices();
      setCaptureDevices(devices.filter((d) => d.flow === "capture"));
      setRenderDevices(devices.filter((d) => d.flow === "render"));
    } catch (e) {
      showNotice(formatError(e), "error");
    }
  }, [showNotice]);

  const refreshProcesses = useCallback(async () => {
    try {
      setProcesses(await listAudioProcesses());
    } catch (e) {
      showNotice(formatError(e), "error");
    }
  }, [showNotice]);

  const refreshRoute = useCallback(async () => {
    const seq = ++routeFetchSeqRef.current;
    try {
      const snap = await getRouteSnapshot();
      // 仅应用最新序号的快照，避免并发 SEND_OPS 响应乱序回写旧状态。
      if (seq === routeFetchSeqRef.current) {
        setRoute(snap);
      }
    } catch (e) {
      if (seq === routeFetchSeqRef.current) {
        showNotice(formatError(e), "error");
      }
    }
  }, [showNotice]);

  /** 防抖持久化：合并高频 send 参数微调（如拖动增益条），减少磁盘与 IPC 竞争。 */
  const scheduleSaveConfig = useCallback(() => {
    if (saveTimerRef.current !== null) {
      window.clearTimeout(saveTimerRef.current);
    }
    saveTimerRef.current = window.setTimeout(() => {
      saveTimerRef.current = null;
      void saveConfig().catch(() => {});
    }, 250);
  }, []);

  const flushSaveConfig = useCallback(async () => {
    if (saveTimerRef.current !== null) {
      window.clearTimeout(saveTimerRef.current);
      saveTimerRef.current = null;
    }
    await saveConfig().catch(() => {});
  }, []);

  const refreshEngineState = useCallback(async () => {
    try {
      setEngineState(await getEngineState());
    } catch (e) {
      showNotice(formatError(e), "error");
    }
  }, [showNotice]);

  const refreshPresets = useCallback(async () => {
    try {
      setPresets(await listPresets());
    } catch {
      /* 浏览器预览或未初始化时保持空列表 */
    }
  }, []);

  const announcePresetReport = useCallback(
    (
      report: PresetSwitchReport,
      prefixKey:
        | "notice.presetSwitchedPrefix"
        | "notice.presetCreatedPrefix"
        | "notice.presetDuplicatedPrefix" = "notice.presetSwitchedPrefix",
    ) => {
      const prefix = tRef.current(prefixKey);
      if (report.engine_restarted) {
        showNotice(
          tRef.current("notice.presetWithReload", {
            prefix,
            name: report.active_preset_name,
          }),
        );
      } else if (report.engine_stopped_reason) {
        showNotice(
          tRef.current("notice.presetWithStopped", {
            prefix,
            name: report.active_preset_name,
            reason: report.engine_stopped_reason,
          }),
          "info",
        );
      } else {
        showNotice(
          tRef.current("notice.presetSimple", {
            prefix,
            name: report.active_preset_name,
          }),
        );
      }
    },
    [showNotice],
  );

  const doSwitchPreset = useCallback(
    async (presetId: string) => {
      if (presetBusy) return false;
      setPresetBusy(true);
      try {
        const report = await switchPreset(presetId);
        setPresets(report.presets);
        announcePresetReport(report);
        await Promise.all([refreshRoute(), refreshEngineState()]);
        return true;
      } catch (e) {
        showNotice(formatError(e), "error");
        return false;
      } finally {
        setPresetBusy(false);
      }
    },
    [presetBusy, announcePresetReport, refreshRoute, refreshEngineState, showNotice],
  );

  const doCreatePreset = useCallback(
    async (name: string, fromCurrent: boolean, activate: boolean) => {
      if (presetBusy) return false;
      setPresetBusy(true);
      try {
        const report = await createPreset(name, fromCurrent, activate);
        setPresets(report.presets);
        if (activate) {
          announcePresetReport(report, "notice.presetCreatedPrefix");
          await Promise.all([refreshRoute(), refreshEngineState()]);
        } else {
          showNotice(tRef.current("notice.presetCreated", { name: name.trim() }));
        }
        return true;
      } catch (e) {
        showNotice(formatError(e), "error");
        return false;
      } finally {
        setPresetBusy(false);
      }
    },
    [presetBusy, announcePresetReport, refreshRoute, refreshEngineState, showNotice],
  );

  const doDuplicatePreset = useCallback(
    async (sourceId: string, name: string | null = null, activate = false) => {
      if (presetBusy) return false;
      setPresetBusy(true);
      try {
        const report = await duplicatePreset(sourceId, name, activate);
        setPresets(report.presets);
        if (activate) {
          announcePresetReport(report, "notice.presetDuplicatedPrefix");
          await Promise.all([refreshRoute(), refreshEngineState()]);
        } else {
          showNotice(tRef.current("notice.presetDuplicated"));
        }
        return true;
      } catch (e) {
        showNotice(formatError(e), "error");
        return false;
      } finally {
        setPresetBusy(false);
      }
    },
    [presetBusy, announcePresetReport, refreshRoute, refreshEngineState, showNotice],
  );

  const doRenamePreset = useCallback(
    async (presetId: string, name: string) => {
      if (presetBusy) return false;
      setPresetBusy(true);
      try {
        const next = await renamePreset(presetId, name);
        setPresets(next);
        showNotice(tRef.current("notice.presetRenamed", { name: name.trim() }));
        return true;
      } catch (e) {
        showNotice(formatError(e), "error");
        return false;
      } finally {
        setPresetBusy(false);
      }
    },
    [presetBusy, showNotice],
  );

  const doDeletePreset = useCallback(
    async (presetId: string) => {
      if (presetBusy) return false;
      setPresetBusy(true);
      try {
        const report = await deletePreset(presetId);
        setPresets(report.presets);
        await Promise.all([refreshRoute(), refreshEngineState()]);
        if (report.engine_restarted) {
          showNotice(
            tRef.current("notice.presetDeletedReload", {
              name: report.active_preset_name,
            }),
          );
        } else if (report.engine_stopped_reason) {
          showNotice(
            tRef.current("notice.presetDeletedStopped", {
              name: report.active_preset_name,
              reason: report.engine_stopped_reason,
            }),
            "info",
          );
        } else {
          showNotice(tRef.current("notice.presetDeleted"));
        }
        return true;
      } catch (e) {
        showNotice(formatError(e), "error");
        return false;
      } finally {
        setPresetBusy(false);
      }
    },
    [presetBusy, refreshRoute, refreshEngineState, showNotice],
  );

  const refreshAll = useCallback(async () => {
    setLoading(true);
    try {
      await Promise.all([
        refreshDevices(),
        refreshProcesses(),
        refreshRoute(),
        refreshEngineState(),
      ]);
    } finally {
      setLoading(false);
    }
  }, [refreshDevices, refreshProcesses, refreshRoute, refreshEngineState]);

  // ---------- 通用命令包装 ----------

  // 拓扑类操作（增删节点或连线）会改变引擎结构，需重启引擎才能生效。
  const TOPOLOGY_OPS = new Set<string>([
    "add_source",
    "add_output_channel",
    "add_external_output",
    "remove_source",
    "remove_output_channel",
    "remove_external_output",
    "add_send",
    "add_send_to_output",
    "remove_send",
    "set_send_channel_map",
    "replace_process_source_with_device",
    "rebind_source_device",
    "rebind_external_output_device",
  ]);

  // send 级热更新（enabled/muted/gain）：直接下发给运行中的引擎，不需重启，
  // 彼此独立。因此绕过 busyRef 串行锁，避免并发调用被静默丢弃（一个节点
  // 可能有多条 send，开关需全部生效）。
  const SEND_OPS = new Set<string>([
    "set_send_enabled",
    "set_send_muted",
    "set_send_gain",
    "set_node_dsp",
  ]);

  const dspTimersRef = useRef<Map<string, number>>(new Map());
  const dspPendingRef = useRef<
    Map<
      string,
      { target: DspNodeTarget; id: string; dsp: NodeDspConfig; noticeText?: string }
    >
  >(new Map());
  const dspInFlightRef = useRef<Set<string>>(new Set());

  const restartEngineIfRunning = useCallback(
    async (okMessage: string) => {
      if (!engineStateRef.current.running) return;
      try {
        showNotice(tRef.current("notice.engineRestarted", { msg: okMessage }));
        await stopEngine();
        await startEngine();
      } catch (e) {
        showNotice(formatError(e), "error");
      } finally {
        await refreshEngineState();
      }
    },
    [showNotice, refreshEngineState],
  );

  const runEdit = useCallback(
    async (
      req: RouteEditRequest,
      okMessage: string,
      options?: { skipRestart?: boolean },
    ) => {
      const isSend = SEND_OPS.has(req.op);
      if (!isSend) {
        if (busyRef.current) return false;
        busyRef.current = true;
      }
      let editApplied = false;
      try {
        await applyRouteEdit(req);
        editApplied = true;
        if (isSend) {
          // send 级热更新：草稿与运行中引擎已同步，无需重启。
          showNotice(okMessage);
        } else {
          const isTopology = TOPOLOGY_OPS.has(req.op);
          if (isTopology && !options?.skipRestart && engineStateRef.current.running) {
            // 拓扑变更需重启引擎才生效，明确告知并自动重启。
            showNotice(tRef.current("notice.engineRestarted", { msg: okMessage }));
            await stopEngine();
            await startEngine();
          } else {
            showNotice(okMessage);
          }
        }
      } catch (e) {
        showNotice(formatError(e), "error");
      } finally {
        if (!isSend) busyRef.current = false;
        // 路由编辑成功后即持久化（即便后续自动重启因拓扑尚不完整而失败，也不丢已连接的半段连线）。
        if (editApplied) {
          if (isSend) scheduleSaveConfig();
          else await flushSaveConfig();
        }
        await refreshRoute();
        if (!isSend) {
          await refreshEngineState();
        }
      }
      return editApplied;
    },
    [showNotice, refreshRoute, refreshEngineState, scheduleSaveConfig, flushSaveConfig],
  );

  // ---------- 引擎控制 ----------

  const doStartEngine = useCallback(async () => {
    try {
      await startEngine();
      showNotice(tRef.current("notice.engineStarted"));
    } catch (e) {
      showNotice(formatError(e), "error");
    } finally {
      await refreshEngineState();
    }
  }, [showNotice, refreshEngineState]);

  const doStopEngine = useCallback(async () => {
    try {
      await stopEngine();
      showNotice(tRef.current("notice.engineStopped"));
    } catch (e) {
      showNotice(formatError(e), "error");
    } finally {
      await refreshEngineState();
    }
  }, [showNotice, refreshEngineState]);

  const doReconnect = useCallback(async () => {
    try {
      await requestReconnect();
      showNotice(tRef.current("notice.reconnectTriggered"));
    } catch (e) {
      showNotice(formatError(e), "error");
    } finally {
      await refreshEngineState();
    }
  }, [showNotice, refreshEngineState]);

  // ---------- 拓扑编辑 ----------


  /** 新增音源并自动连到第一个输出通道（若该音源尚无连线）；合并为单次引擎重启。 */
  const addSourceWithAutoConnect = useCallback(
    async (
      req: { kind: "process_loopback" | "device_capture" | "device_loopback" | "vban"; display_name: string; endpoint_id: string | null; process_id: number | null; executable_path?: string | null; stream_name?: string | null },
    ) => {
      const srcId = freshId("src");
      const added = await runEdit(
        {
          op: "add_source",
          id: srcId,
          kind: req.kind,
          display_name: req.display_name,
          endpoint_id: req.endpoint_id,
          process_id: req.process_id,
          executable_path: req.executable_path ?? null,
          stream_name: req.stream_name ?? null,
        },
        tRef.current("notice.sourceAdded"),
        { skipRestart: true },
      );
      if (!added) return;
      // 新建音源后，若已存在输出通道且该音源尚无连线，则自动连到第一个输出通道并在最后重启一次引擎。
      const snap = await getRouteSnapshot();
      const hasSend = snap.sends.some((s) => s.source === srcId);
      if (!hasSend && snap.output_channels.length > 0) {
        await runEdit(
          {
            op: "add_send",
            id: freshId("send"),
            source_id: srcId,
            output_channel_id: snap.output_channels[0].id,
          },
          tRef.current("notice.sourceAddedWired"),
        );
      } else {
        await restartEngineIfRunning(tRef.current("notice.sourceAdded"));
      }
    },
    [runEdit, restartEngineIfRunning],
  );

function cleanProcessName(name: string): string {
  // 去掉 .exe / .EXE 等可执行后缀
  return name.replace(/\.exe$/i, "");
}

  /** 从进程回环添加音源（Process Loopback）。 */
  const addSourceFromProcess = useCallback(
    async (process: ProcessBrief) => {
      await addSourceWithAutoConnect({
        kind: "process_loopback",
        display_name: cleanProcessName(process.name),
        endpoint_id: null,
        process_id: process.pid,
        executable_path: process.executable_path,
      });
    },
    [addSourceWithAutoConnect],
  );

  /** 从设备添加音源：麦克风（device_capture）或设备回环（device_loopback）。
   *  返回新创建的 source id，便于调用方迁移连线。 */
  const addSourceFromDevice = useCallback(
    async (device: DeviceBrief, kind: "device_capture" | "device_loopback") => {
      const srcId = freshId("src");
      const added = await runEdit(
        {
          op: "add_source",
          id: srcId,
          kind,
          display_name: device.name,
          endpoint_id: device.id,
          process_id: null,
          executable_path: undefined,
        },
        "已添加音源",
        { skipRestart: true },
      );
      if (!added) return null;
      // 新建音源后，若已存在输出通道且该音源尚无连线，则自动连到第一个输出通道并在最后重启一次引擎。
      const snap = await getRouteSnapshot();
      const hasSend = snap.sends.some((s) => s.source === srcId);
      if (!hasSend && snap.output_channels.length > 0) {
        await runEdit(
          {
            op: "add_send",
            id: freshId("send"),
            source_id: srcId,
            output_channel_id: snap.output_channels[0].id,
          },
          "已添加音源并自动连线",
        );
      } else {
        await restartEngineIfRunning("已添加音源");
      }
      return srcId;
    },
    [runEdit, restartEngineIfRunning],
  );

  /** 从 VBAN 网络节点添加音源（接收远端音频）。 */
  const addVbanSource = useCallback(
    async (displayName: string, streamName: string) => {
      await addSourceWithAutoConnect({
        kind: "vban",
        display_name: displayName,
        endpoint_id: null,
        process_id: null,
        executable_path: null,
        stream_name: streamName,
      });
    },
    [addSourceWithAutoConnect],
  );

  /** 手动添加一个 VBAN 网络节点（mDNS 不可用时的回退），加入可选列表。 */
  const addManualNode = useCallback(
    async (params: {
      name: string;
      address: string;
      port: number;
      stream_name: string;
      sample_rate?: number;
      channels?: number;
    }) => {
      try {
        const node = await addManualVbanNode(params);
        setNetworkNodes((prev) => {
          const exists = prev.some((n) => n.node_id === node.node_id);
          if (exists) return prev.map((n) => (n.node_id === node.node_id ? node : n));
          return [...prev, node];
        });
        showNotice(tRef.current("notice.vbanNodeAdded", { name: node.name }));
        return node;
      } catch (e) {
        showNotice(formatError(e), "error");
        return null;
      }
    },
    [showNotice],
  );

  const addOutputChannel = useCallback(async () => {
    await runEdit(
      {
        op: "add_output_channel",
        id: freshId("ch"),
        display_name: tRef.current("router.defaultChannelName", {
          index: route.output_channels.length + 1,
        }),
      },
      tRef.current("notice.channelAdded"),
    );
  }, [runEdit, route.output_channels.length]);

  const removeSource = useCallback(
    async (id: string) => {
      await runEdit({ op: "remove_source", id }, tRef.current("notice.sourceRemoved"));
    },
    [runEdit],
  );

  const removeOutputChannel = useCallback(
    async (id: string) => {
      await runEdit(
        { op: "remove_output_channel", id },
        tRef.current("notice.channelRemoved"),
      );
    },
    [runEdit],
  );

  const removeExternalOutput = useCallback(
    async (id: string) => {
      await runEdit(
        { op: "remove_external_output", id },
        tRef.current("notice.monitorRemoved"),
      );
    },
    [runEdit],
  );

  /** 在 source 与 output_channel 之间添加一条 send */
  const addSend = useCallback(
    async (sourceId: string, outputChannelId: string) => {
      await runEdit(
        {
          op: "add_send",
          id: freshId("send"),
          source_id: sourceId,
          output_channel_id: outputChannelId,
        },
        tRef.current("notice.sendAdded"),
      );
    },
    [runEdit],
  );

  /** 在 output_channel 与 external_output 之间添加一条 send */
  const addSendToOutput = useCallback(
    async (outputChannelId: string, externalOutputId: string) => {
      await runEdit(
        {
          op: "add_send_to_output",
          id: freshId("send"),
          output_channel_id: outputChannelId,
          external_output_id: externalOutputId,
        },
        tRef.current("notice.sendAdded"),
      );
    },
    [runEdit],
  );

  const addExternalOutput = useCallback(
    async (device: DeviceBrief) => {
      const externalId = freshId("out");
      const added = await runEdit(
        {
          op: "add_external_output",
          id: externalId,
          endpoint_id: device.id,
          display_name: device.name,
        },
        tRef.current("notice.monitorAdded"),
        { skipRestart: true },
      );
      if (!added) return;

      // 自动把新外部输出与第一个输出通道连线（若存在且尚未连线），合并为单次引擎重启。
      const latest = await getRouteSnapshot();
      const channel = latest.output_channels[0];
      const external = latest.external_outputs.find((output) => output.id === externalId);
      if (channel && external) {
        const existing = latest.sends.find(
          (s) =>
            s.output_channel === channel.id && s.external_output === external.id,
        );
        if (!existing) {
          await addSendToOutput(channel.id, external.id);
          return;
        }
      }
      await restartEngineIfRunning(tRef.current("notice.monitorAdded"));
    },
    [runEdit, addSendToOutput, restartEngineIfRunning],
  );

  /** 添加 VBAN 网络发送目标（把混音发送到远端节点）。 */
  const addVbanExternalOutput = useCallback(
    async (displayName: string, streamName: string, remoteAddr: string) => {
      const externalId = freshId("out");
      const added = await runEdit(
        {
          op: "add_external_output",
          id: externalId,
          endpoint_id: "vban",
          display_name: displayName,
          kind: "vban",
          stream_name: streamName,
          remote_addr: remoteAddr,
        },
        tRef.current("notice.vbanOutputAdded"),
        { skipRestart: true },
      );
      if (!added) return;

      // 自动连到第一个输出通道（若存在且尚未连线），合并为单次引擎重启。
      const latest = await getRouteSnapshot();
      const channel = latest.output_channels[0];
      const external = latest.external_outputs.find((output) => output.id === externalId);
      if (channel && external) {
        const existing = latest.sends.find(
          (s) => s.output_channel === channel.id && s.external_output === external.id,
        );
        if (!existing) {
          await addSendToOutput(channel.id, external.id);
          return;
        }
      }
      await restartEngineIfRunning(tRef.current("notice.vbanOutputAdded"));
    },
    [runEdit, addSendToOutput, restartEngineIfRunning],
  );

  // ---------- 默认拓扑初始化 ----------

  // 防止初始化并发/重复执行
  const defaultInitRef = useRef(false);

  /**
   * 当路由完全为空（无任何 source / output_channel / external_output）时，
   * 自动建立默认拓扑：仅默认创建 1 个输出通道，方便用户在此基础上添加音源
   * （自动连线）与手动添加外部输出。外部输出需用户选择真实设备，故不自动创建。
   * 仅在首启且路由为空时执行一次，避免每次启动重复追加通道。
   */
  const ensureDefaultTopology = useCallback(async () => {
    if (defaultInitRef.current) return;
    defaultInitRef.current = true;
    try {
      // 以实时快照判断路由是否已非空，防止已有配置下重复创建通道。
      const snap = await getRouteSnapshot();
      if (
        snap.sources.length > 0 ||
        snap.output_channels.length > 0 ||
        snap.external_outputs.length > 0
      ) {
        return;
      }
      await addOutputChannel();
    } catch (e) {
      showNotice(formatError(e), "error");
    }
  }, [addOutputChannel, showNotice]);

  const removeSend = useCallback(
    async (sendId: string) => {
      await runEdit({ op: "remove_send", id: sendId }, tRef.current("notice.sendRemoved"));
    },
    [runEdit],
  );

  const setSendEnabled = useCallback(
    async (sendId: string, enabled: boolean) => {
      await runEdit(
        { op: "set_send_enabled", id: sendId, enabled },
        tRef.current(enabled ? "notice.sendEnabled" : "notice.sendDisabled"),
      );
    },
    [runEdit],
  );

  const setSendMuted = useCallback(
    async (sendId: string, muted: boolean) => {
      await runEdit(
        { op: "set_send_muted", id: sendId, muted },
        tRef.current(muted ? "notice.muted" : "notice.unmuted"),
      );
    },
    [runEdit],
  );

  const setSendGain = useCallback(
    async (sendId: string, gainDb: number) => {
      await runEdit(
        { op: "set_send_gain", id: sendId, gain_db: gainDb },
        tRef.current("notice.gainUpdated"),
      );
    },
    [runEdit],
  );

  // ---------- 节点轻量 DSP 热更新（30ms 尾节流 + 串行保序） ----------

  const flushNodeDspKey = useCallback(
    async (key: string) => {
      if (dspInFlightRef.current.has(key)) return;
      const pending = dspPendingRef.current.get(key);
      if (!pending) return;
      dspPendingRef.current.delete(key);
      dspInFlightRef.current.add(key);
      try {
        await applyRouteEdit({
          op: "set_node_dsp",
          target: pending.target,
          id: pending.id,
          dsp: pending.dsp,
        });
        scheduleSaveConfig();
        if (pending.noticeText) {
          showNotice(pending.noticeText);
        }
      } catch (e) {
        showNotice(formatError(e), "error");
        await refreshRoute();
      } finally {
        dspInFlightRef.current.delete(key);
        if (dspPendingRef.current.has(key)) {
          void flushNodeDspKey(key);
        }
      }
    },
    [scheduleSaveConfig, showNotice, refreshRoute],
  );

  const setNodeDsp = useCallback(
    (
      target: DspNodeTarget,
      id: string,
      dsp: NodeDspConfig,
      options?: { immediate?: boolean; noticeText?: string },
    ) => {
      setRoute((prev) => {
        if (target === "source") {
          return {
            ...prev,
            sources: prev.sources.map((s) => (s.id === id ? { ...s, dsp } : s)),
          };
        }
        if (target === "bus") {
          return {
            ...prev,
            output_channels: prev.output_channels.map((b) =>
              b.id === id ? { ...b, dsp } : b,
            ),
          };
        }
        return {
          ...prev,
          external_outputs: prev.external_outputs.map((ext) =>
            ext.id === id ? { ...ext, dsp } : ext,
          ),
        };
      });

      const key = `${target}:${id}`;
      dspPendingRef.current.set(key, {
        target,
        id,
        dsp,
        noticeText: options?.noticeText,
      });

      const existingTimer = dspTimersRef.current.get(key);
      if (existingTimer !== undefined) {
        window.clearTimeout(existingTimer);
        dspTimersRef.current.delete(key);
      }

      if (options?.immediate) {
        void flushNodeDspKey(key);
      } else {
        const timer = window.setTimeout(() => {
          dspTimersRef.current.delete(key);
          void flushNodeDspKey(key);
        }, 30);
        dspTimersRef.current.set(key, timer);
      }
    },
    [flushNodeDspKey],
  );

  useEffect(() => {
    const timers = dspTimersRef.current;
    return () => {
      timers.forEach((timer) => window.clearTimeout(timer));
      timers.clear();
    };
  }, []);

  // ---------- 节点重命名 ----------

  /** 重命名音源（仅改显示名，不影响拓扑；引擎需重启才反映到运行中图）。 */
  const renameSource = useCallback(
    async (id: string, displayName: string) => {
      await runEdit(
        { op: "set_source_name", id, display_name: displayName },
        tRef.current("notice.sourceRenamed"),
      );
    },
    [runEdit],
  );

  /** 重命名输出通道。 */
  const renameOutputChannel = useCallback(
    async (id: string, displayName: string) => {
      await runEdit(
        { op: "set_output_channel_name", id, display_name: displayName },
        tRef.current("notice.channelRenamed"),
      );
    },
    [runEdit],
  );

  /** 重命名外部输出（Monitor）。 */
  const renameExternalOutput = useCallback(
    async (id: string, displayName: string) => {
      await runEdit(
        { op: "set_external_output_name", id, display_name: displayName },
        tRef.current("notice.monitorRenamed"),
      );
    },
    [runEdit],
  );

  // ---------- send 通道映射（channel map）编辑 ----------

  /**
   * 设置某条 send 的通道映射（input -> output 声道映射）。
   * 该变更无对应的引擎热更新命令，需重启引擎才能生效；若引擎正在运行会
   * 在 runEdit 内自动重启以应用（channel map 属拓扑级参数）。
   */
  const setSendChannelMap = useCallback(
    async (sendId: string, channelMap: [number, number][]) => {
      await runEdit(
        {
          op: "set_send_channel_map",
          id: sendId,
          channel_map: channelMap,
        },
        tRef.current("notice.channelMapUpdated"),
      );
    },
    [runEdit],
  );

  /**
   * 把一条 ProcessLoopback 音源切换为对应的设备捕获音源。
   *
   * 场景：某些软件（如 WO Mic）的控制进程本身不产生音频，真正的声音在
   * 同名的虚拟麦克风设备里。当用户选了进程却发现没声音时，可一键改用
   * 设备捕获，并保留原有的输出连线、增益、静音与通道映射。
   */
  const switchProcessSourceToDevice = useCallback(
    async (oldSourceId: string, device: DeviceBrief) => {
      await runEdit(
        {
          op: "replace_process_source_with_device",
          old_source_id: oldSourceId,
          new_source_id: freshId("src"),
          endpoint_id: device.id,
          display_name: device.name,
        },
        tRef.current("notice.switchedToDevice"),
      );
    },
    [runEdit],
  );

  /** 手动重新绑定硬件音源的 WASAPI endpoint，保留全部连线、增益、静音与通道映射。 */
  const rebindSourceDevice = useCallback(
    async (
      sourceId: string,
      device: DeviceBrief,
      kind: "device_capture" | "device_loopback",
    ) => {
      await runEdit(
        {
          op: "rebind_source_device",
          id: sourceId,
          kind,
          endpoint_id: device.id,
          device_name: device.name,
        },
        tRef.current("notice.reboundSource", { name: device.name }),
      );
    },
    [runEdit],
  );

  /** 手动重新绑定硬件外部输出的 WASAPI endpoint，保留全部连线、增益、静音与通道映射。 */
  const rebindExternalOutputDevice = useCallback(
    async (externalId: string, device: DeviceBrief) => {
      await runEdit(
        {
          op: "rebind_external_output_device",
          id: externalId,
          endpoint_id: device.id,
          device_name: device.name,
        },
        tRef.current("notice.reboundMonitor", { name: device.name }),
      );
    },
    [runEdit],
  );

  // ---------- 事件订阅 ----------

  useEffect(() => {
    let active = true;
    const unlisteners: Array<() => void> = [];
    const register = (p: Promise<() => void>) => {
      void p.then((fn) => {
        if (!active) {
          fn();
        } else {
          unlisteners.push(fn);
        }
      });
    };

    void (async () => {
      // 1) 设备/进程/引擎状态先行刷新（loadConfig 不依赖它们）。
      await Promise.all([refreshDevices(), refreshProcesses(), refreshEngineState()]);
      if (!active) return;
      // 2) 尝试加载上次保存的路由配置。
      let loaded = false;
      try {
        loaded = await loadConfig();
      } catch (e) {
        if (active) showNotice(formatError(e), "error");
      }
      if (!active) return;
      if (loaded) {
        // 已加载配置：直接刷新快照与预设列表，不建立默认拓扑。
        await Promise.all([refreshRoute(), refreshPresets()]);
      } else {
        // 无配置文件：刷新空快照后建立默认拓扑（仅首启/清空时）。
        await refreshRoute();
        await ensureDefaultTopology();
        // 默认拓扑建立后自动持久化一次，避免下次启动又走默认初始化。
        await saveConfig().catch(() => {});
        await refreshPresets();
      }
    })();

    register(
      onEngineStateChanged((payload) => {
        if (!active) return;
        // 状态事件仅携带 state/running；failed/last_error 等完整失败详情
        // 需重新拉取引擎状态快照，确保失败界面正确刷新。
        void refreshEngineState();
        const labels: Record<string, string> = {
          stopped: tRef.current("state.stopped"),
          running: tRef.current("state.running"),
          degraded: tRef.current("notice.engineStateDegraded"),
          reconnecting: tRef.current("notice.engineStateReconnecting"),
          failed: tRef.current("notice.engineStateFailed"),
        };
        const stateKey = payload.state.toLowerCase();
        setNotice({
          text: tRef.current("notice.engineState", {
            state: labels[stateKey] ?? payload.state,
          }),
          kind: stateKey === "failed" || stateKey === "degraded" ? "error" : "info",
        });
      }),
    );
    register(
      onEngineStatsChanged((payload) => {
        if (active) setStats(payload);
      }),
    );
    register(
      onDeviceLost((endpointId) => {
        if (active) {
          setNotice({
            text: tRef.current("notice.deviceLost", { id: endpointId }),
            kind: "error",
          });
        }
      }),
    );
    register(
      onDeviceRestored((endpointId) => {
        if (active) {
          setNotice({
            text: tRef.current("notice.deviceRestored", { id: endpointId }),
            kind: "info",
          });
        }
      }),
    );
    register(
      onDevicesRebound((items) => {
        if (!active || items.length === 0) return;
        const preview = items
          .slice(0, 2)
          .map((item) => item.display_name)
          .join(", ");
        const suffix =
          items.length > 2
            ? tRef.current("notice.devicesReboundMore", { count: items.length })
            : "";
        setNotice({
          text: tRef.current("notice.devicesRebound", { preview, suffix }),
          kind: "info",
        });
        void refreshDevices();
        void refreshRoute();
      }),
    );
    register(
      onProcessRestored((_sourceId, pid) => {
        if (!active) return;
        setNotice({
          text: tRef.current("notice.processRestored", { pid }),
          kind: "info",
        });
        void refreshAll();
        // 引擎运行中：PID 已变，需重启以用新 PID 重建捕获流
        if (engineStateRef.current.running) {
          void doStartEngine();
        }
      }),
    );
    // 权威状态 revision 变更（含远程 Web 控制台修改增益/静音/连线）：防抖同步桌面视图。
    let revSyncTimer: number | null = null;
    register(
      onStateRevisionChanged(() => {
        if (!active) return;
        if (revSyncTimer !== null) window.clearTimeout(revSyncTimer);
        revSyncTimer = window.setTimeout(() => {
          revSyncTimer = null;
          if (active && !busyRef.current) {
            void refreshRoute();
            void refreshPresets();
          }
        }, 100);
      }),
    );
    // 局域网 VBAN 节点上线/下线，维护 networkNodes（排除本机自身）。
    register(
      onNodeResolved((node) => {
        if (!active || node.node_id === localNodeIdRef.current) return; // 本机，忽略
        setNetworkNodes((prev) => {
          const exists = prev.some((n) => n.node_id === node.node_id);
          if (exists) return prev.map((n) => (n.node_id === node.node_id ? node : n));
          return [...prev, node];
        });
      }),
    );
    register(
      onNodeRemoved((nodeId) => {
        if (!active) return;
        setNetworkNodes((prev) => prev.filter((n) => n.node_id !== nodeId));
      }),
    );

    // 初始拉取：先取本机身份（用于排除自身），再拉节点快照。
    void (async () => {
      try {
        const id = await getNodeIdentity();
        if (!active) return;
        localNodeIdRef.current = id.node_id;
        // 清理身份拉取期间可能混入的本机节点。
        setNetworkNodes((prev) => prev.filter((n) => n.node_id !== id.node_id));
      } catch {
        /* 身份获取失败时不过滤 */
      }
      try {
        const list = await getNetworkNodes();
        if (!active) return;
        setNetworkNodes(list.filter((n) => n.node_id !== localNodeIdRef.current));
      } catch {
        /* 节点拉取失败保持空 */
      }
    })();

    return () => {
      active = false;
      if (revSyncTimer !== null) window.clearTimeout(revSyncTimer);
      if (saveTimerRef.current !== null) {
        window.clearTimeout(saveTimerRef.current);
        saveTimerRef.current = null;
      }
      for (const fn of unlisteners) fn();
    };
  }, [refreshAll, refreshDevices, refreshProcesses, refreshRoute, refreshEngineState, refreshPresets, ensureDefaultTopology, showNotice, doStartEngine]);

  const meterLevel = useMemo(() => {
    if (!stats) return 0;
    // captured_peak 约为 0..1；做 0..100 映射并夹紧
    const raw = Math.min(1, Math.max(0, stats.captured_peak));
    return Math.round(raw * 100);
  }, [stats]);

  // 把幅度（0..1）映射为 0..100 的电平值并夹紧。
  const ampToLevel = useCallback((amp: number) => {
    const raw = Math.min(1, Math.max(0, amp));
    return Math.round(raw * 100);
  }, []);

  // 每条 send 的逐通道（L/R）峰值，键为 send id，值为 [L(0..100), R(0..100)]。
  const sendMeter = useMemo(() => {
    const map: Record<string, [number, number]> = {};
    if (stats?.send_peaks) {
      for (const [id, [l, r]] of Object.entries(stats.send_peaks)) {
        map[id] = [ampToLevel(l), ampToLevel(r)];
      }
    }
    return map;
  }, [stats, ampToLevel]);

  // 聚合某节点所有相关 send 的逐通道峰值（取 max），得到该节点的 L/R 电平。
  // source / external 的 send 由 route 关联；channel 作为 send 的任一端参与。
  const nodeMeter = useCallback(
    (sendIds: string[]): [number, number] => {
      let l = 0;
      let r = 0;
      for (const id of sendIds) {
        const m = sendMeter[id];
        if (m) {
          if (m[0] > l) l = m[0];
          if (m[1] > r) r = m[1];
        }
      }
      return [l, r];
    },
    [sendMeter],
  );

  const sourceSendIds = useCallback(
    (sourceId: string) => route.sends.filter((s) => s.source === sourceId).map((s) => s.id),
    [route.sends],
  );
  const externalSendIds = useCallback(
    (externalId: string) =>
      route.sends.filter((s) => s.external_output === externalId).map((s) => s.id),
    [route.sends],
  );
  const channelSendIds = useCallback(
    (channelId: string) =>
      route.sends.filter((s) => s.output_channel === channelId).map((s) => s.id),
    [route.sends],
  );

  /** 从后端加载应用设置并同步到本地 state。 */
  const loadSettings = useCallback(async () => {
    try {
      const s = await getSettings();
      setSettings(s);
    } catch (e) {
      console.error("加载设置失败:", e);
    }
  }, []);

  /** 更新应用设置并持久化，成功后同步本地 state；失败时弹出错误提示。 */
  const updateSettings = useCallback(
    async (patch: Partial<AppSettings>) => {
      try {
        const next = await apiUpdateSettings({
          theme: patch.theme,
          language: patch.language,
          start_on_boot: patch.start_on_boot,
          launch_hidden: patch.launch_hidden,
          mute_local_output: patch.mute_local_output,
        });
        setSettings(next);
        return next;
      } catch (e) {
        showNotice(formatError(e), "error");
        return null;
      }
    },
    [showNotice],
  );

  return {
    captureDevices,
    renderDevices,
    processes,
    networkNodes,
    route,
    engineState,
    stats,
    notice,
    loading,
    presets,
    presetBusy,
    settings,
    locale,
    t,
    loadSettings,
    updateSettings,
    refreshPresets,
    doSwitchPreset,
    doCreatePreset,
    doDuplicatePreset,
    doRenamePreset,
    doDeletePreset,
    meterLevel,
    sendMeter,
    nodeMeter,
    sourceSendIds,
    externalSendIds,
    channelSendIds,
    setNotice,
    refreshAll,
    refreshDevices,
    refreshProcesses,
    doStartEngine,
    doStopEngine,
    doReconnect,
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
    ensureDefaultTopology,
    removeSend,
    setSendEnabled,
    setSendMuted,
    setSendGain,
    setNodeDsp,
    renameSource,
    renameOutputChannel,
    renameExternalOutput,
    setSendChannelMap,
  };
}

export type LoopMaster = ReturnType<typeof useLoopMaster>;
