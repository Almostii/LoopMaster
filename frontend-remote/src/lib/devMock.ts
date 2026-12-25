import {
  MAX_GAIN_DB,
  MIN_GAIN_DB,
  type MeterEntry,
  type MonitorStatus,
  type RemoteState,
} from "./protocol";
import type { ConnectionStatus, MonitorDiag } from "./useRemoteConsole";

export type DemoMode = "1" | "stopped" | "connecting" | "revoked";

function createDemoState(engineStatus: "running" | "stopped"): RemoteState {
  return {
    state_revision: 12,
    engine_status: engineStatus,
    sample_rate: 48000,
    monitor_available: engineStatus === "running" ? ["bus-main"] : [],
    active_preset_id: "preset-default",
    presets: [
      { id: "preset-default", name: "日常默认" },
      { id: "preset-game", name: "游戏开黑" },
    ],
    sources: [
      {
        id: "src-cloudmusic",
        kind: "process_loopback",
        display_name: "cloudmusic",
        endpoint_id: null,
        process_id: 4210,
      },
      {
        id: "src-oopz",
        kind: "process_loopback",
        display_name: "oopz",
        endpoint_id: null,
        process_id: 5832,
      },
      {
        id: "src-loopback-in",
        kind: "device_capture",
        display_name: "Loop-back 1/2 (3- Audient iD14)",
        endpoint_id: "dev-in-1",
        process_id: null,
      },
      {
        id: "src-dell-loop",
        kind: "device_loopback",
        display_name: "DELL S2725QS (NVIDIA High Definition Audio)",
        endpoint_id: "dev-loop-1",
        process_id: null,
      },
    ],
    output_channels: [
      { id: "bus-main", display_name: "输出通道 1" },
      { id: "bus-empty", display_name: "输出通道 2" },
    ],
    external_outputs: [
      {
        id: "sink-analogue",
        endpoint_id: "ep-analogue",
        display_name: "Analogue 3/4 (3- Audient iD14)",
        kind: "device",
      },
      {
        id: "sink-mchose",
        endpoint_id: "ep-mchose",
        display_name: "扬声器 (MCHOSE R9)",
        kind: "device",
      },
      {
        id: "sink-dell-out",
        endpoint_id: "ep-dell-out",
        display_name: "DELL S2725QS (NVIDIA High Definition Audio)",
        kind: "device",
      },
    ],
    sends: [
      {
        send_id: "s-1",
        source: "src-cloudmusic",
        output_channel: "bus-main",
        external_output: null,
        gain_db: 0.0,
        muted: false,
        enabled: true,
        channel_map: [
          [0, 0],
          [1, 1],
        ],
      },
      {
        send_id: "s-2",
        source: "src-oopz",
        output_channel: "bus-main",
        external_output: null,
        gain_db: -4.5,
        muted: true,
        enabled: true,
        channel_map: [
          [0, 0],
          [1, 1],
        ],
      },
      {
        send_id: "s-3",
        source: "src-loopback-in",
        output_channel: "bus-main",
        external_output: null,
        gain_db: 0.0,
        muted: false,
        enabled: false,
        channel_map: [
          [0, 0],
          [1, 1],
        ],
      },
      {
        send_id: "s-4",
        source: "src-dell-loop",
        output_channel: "bus-main",
        external_output: null,
        gain_db: 12.0,
        muted: false,
        enabled: true,
        channel_map: [
          [0, 0],
          [1, 1],
        ],
      },
      {
        send_id: "s-5",
        source: null,
        output_channel: "bus-main",
        external_output: "sink-analogue",
        gain_db: 0.0,
        muted: false,
        enabled: false,
        channel_map: [
          [0, 0],
          [1, 1],
        ],
      },
      {
        send_id: "s-6",
        source: null,
        output_channel: "bus-main",
        external_output: "sink-mchose",
        gain_db: 0.0,
        muted: false,
        enabled: true,
        channel_map: [
          [0, 0],
          [1, 1],
        ],
      },
      {
        send_id: "s-7",
        source: null,
        output_channel: "bus-main",
        external_output: "sink-dell-out",
        gain_db: 0.0,
        muted: false,
        enabled: false,
        channel_map: [
          [0, 0],
          [1, 1],
        ],
      },
    ],
  };
}

export interface DemoCallbacks {
  setState: (updater: (prev: RemoteState | null) => RemoteState | null) => void;
  setStatus: (status: ConnectionStatus) => void;
  setRevoked: (revoked: boolean) => void;
  setAvailableBuses: (buses: string[]) => void;
  setMonitorStatus: (status: MonitorStatus) => void;
  setMonitorError: (error: string | null) => void;
  setMonitorPaused: (paused: boolean) => void;
  setPhonePackets: (packets: number) => void;
  setMonitorDiag: (diag: MonitorDiag) => void;
  onMeterFrame: (entries: MeterEntry[]) => void;
  onMeterClear: () => void;
}

export interface DemoController {
  setSendGain: (sendId: string, gainDb: number) => void;
  setSendMuted: (sendId: string, muted: boolean) => void;
  switchPreset: (presetId: string) => void;
  startMonitor: (busId?: string) => Promise<void>;
  stopMonitor: () => Promise<void>;
  resumeMonitor: () => Promise<void>;
  reconnect: () => void;
  dispose: () => void;
}

export function startDevMock(mode: DemoMode, cb: DemoCallbacks): DemoController {
  let meterTimer: number | undefined;
  let monitorTimer: number | undefined;
  let phase = 0;
  let packets = 0;
  let currentState: RemoteState | null = null;

  const stopMeterLoop = () => {
    if (meterTimer !== undefined) {
      window.clearInterval(meterTimer);
      meterTimer = undefined;
    }
    cb.onMeterClear();
  };

  const startMeterLoop = () => {
    if (meterTimer !== undefined) return;
    meterTimer = window.setInterval(() => {
      if (!currentState) return;
      phase += 0.21;
      const entries: MeterEntry[] = [];
      for (let i = 0; i < currentState.sends.length; i++) {
        const send = currentState.sends[i];
        if (!send.enabled || send.muted) continue;
        const base =
          send.send_id === "s-4"
            ? -6
            : send.send_id === "s-1"
              ? -14
              : send.send_id === "s-6"
                ? -11
                : -18;
        const wave = Math.sin(phase + i * 1.17) * 7 + Math.cos(phase * 0.43 + i) * 3.5;
        const spike = send.send_id === "s-4" && Math.sin(phase * 0.35) > 0.8 ? 5.5 : 0;
        const peakDb = Math.max(-60, Math.min(-0.2, base + wave + spike + send.gain_db * 0.28));
        const rmsDb = Math.max(-60, peakDb - 6.5);
        entries.push({ id: send.send_id, peak_db: peakDb, rms_db: rmsDb });
      }
      cb.onMeterFrame(entries);
    }, 33);
  };

  const applyInitial = () => {
    if (mode === "connecting") {
      currentState = null;
      cb.setState(() => null);
      cb.setRevoked(false);
      cb.setStatus("connecting");
      cb.setAvailableBuses([]);
      stopMeterLoop();
      return;
    }
    if (mode === "revoked") {
      currentState = null;
      cb.setState(() => null);
      cb.setRevoked(true);
      cb.setStatus("disconnected");
      cb.setMonitorStatus("permission_required");
      cb.setAvailableBuses([]);
      stopMeterLoop();
      return;
    }
    const engineStatus = mode === "stopped" ? "stopped" : "running";
    currentState = createDemoState(engineStatus);
    cb.setRevoked(false);
    cb.setStatus("connected");
    cb.setState(() => currentState);
    cb.setAvailableBuses(currentState.monitor_available ?? []);
    cb.setMonitorStatus("idle");
    cb.setMonitorError(null);
    cb.setMonitorPaused(false);
    if (engineStatus === "running") {
      startMeterLoop();
    } else {
      stopMeterLoop();
    }
  };

  applyInitial();

  return {
    setSendGain: (sendId, gainDb) => {
      cb.setState((prev) => {
        if (!prev) return prev;
        const next: RemoteState = {
          ...prev,
          state_revision: prev.state_revision + 1,
          sends: prev.sends.map((s) =>
            s.send_id === sendId
              ? { ...s, gain_db: Math.max(MIN_GAIN_DB, Math.min(MAX_GAIN_DB, gainDb)) }
              : s,
          ),
        };
        currentState = next;
        return next;
      });
    },
    setSendMuted: (sendId, muted) => {
      cb.setState((prev) => {
        if (!prev) return prev;
        const next: RemoteState = {
          ...prev,
          state_revision: prev.state_revision + 1,
          sends: prev.sends.map((s) => (s.send_id === sendId ? { ...s, muted } : s)),
        };
        currentState = next;
        return next;
      });
    },
    switchPreset: (presetId) => {
      cb.setState((prev) => {
        if (!prev) return prev;
        const next: RemoteState = {
          ...prev,
          state_revision: prev.state_revision + 1,
          active_preset_id: presetId,
        };
        currentState = next;
        return next;
      });
    },
    startMonitor: async () => {
      if (monitorTimer !== undefined) window.clearInterval(monitorTimer);
      packets = 0;
      cb.setMonitorError(null);
      cb.setMonitorPaused(false);
      cb.setMonitorStatus("connecting");
      cb.setMonitorDiag({
        connState: "connecting",
        iceState: "checking",
        packets: 0,
        bytes: 0,
        audioLevel: null,
      });
      monitorTimer = window.setInterval(() => {
        packets += 48;
        cb.setPhonePackets(packets);
        cb.setMonitorStatus("playing");
        cb.setMonitorDiag({
          connState: "connected",
          iceState: "connected",
          packets,
          bytes: packets * 320,
          audioLevel: 0.42 + 0.18 * Math.sin(packets * 0.05),
        });
      }, 1000);
    },
    stopMonitor: async () => {
      if (monitorTimer !== undefined) {
        window.clearInterval(monitorTimer);
        monitorTimer = undefined;
      }
      packets = 0;
      cb.setPhonePackets(0);
      cb.setMonitorPaused(false);
      cb.setMonitorStatus("idle");
      cb.setMonitorError(null);
      cb.setMonitorDiag({
        connState: "closed",
        iceState: "closed",
        packets: 0,
        bytes: 0,
        audioLevel: null,
      });
    },
    resumeMonitor: async () => {
      cb.setMonitorPaused(false);
    },
    reconnect: () => {
      applyInitial();
    },
    dispose: () => {
      stopMeterLoop();
      if (monitorTimer !== undefined) {
        window.clearInterval(monitorTimer);
        monitorTimer = undefined;
      }
    },
  };
}
