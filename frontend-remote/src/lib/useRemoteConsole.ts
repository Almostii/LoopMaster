import { useCallback, useEffect, useRef, useState } from "react";

import { meterStore } from "./meterStore";
import {
  controlMessage,
  parseMeterFrame,
  type AckMessage,
  type MonitorStatus,
  type RemoteState,
} from "./protocol";

import {
  getActiveRemoteLocale,
  remoteTranslate,
} from "./i18n";
export type ConnectionStatus = "connecting" | "connected" | "reconnecting" | "disconnected";

/** 心跳判定：超过该时长未收到任何消息即认为连接失效并强制重连。 */
const HEARTBEAT_TIMEOUT_MS = 6000;
const HEARTBEAT_CHECK_INTERVAL_MS = 2000;
const RECONNECT_BASE_MS = 1000;
const RECONNECT_MAX_MS = 10000;

/** 信令请求超时：含 WebRTC 协商（服务端等 ICE gathering，上限 3s）。 */
const SIGNAL_TIMEOUT_MS = 15000;

/** 监听 stats 轮询间隔（S3-6 degraded 判定）。 */
const MONITOR_STATS_INTERVAL_MS = 1000;
/** concealed samples 连续增长 N 个采样周期 → degraded。 */
const DEGRADED_STREAK = 3;

export interface MonitorDiag {
  connState: string;
  iceState: string;
  packets: number;
  bytes: number;
  /** 0..1 音频解码电平（来自 WebRTC inbound-rtp.audioLevel，部分浏览器可能为 null）。 */
  audioLevel: number | null;
}

export interface MonitorApi {
  status: MonitorStatus;
  /** 当前可监听的输出通道（initial_state.monitor_available）。 */
  availableBuses: string[];
  /** 最近一次失败原因（用户可读）。 */
  error: string | null;
  /** 手机侧收到的 RTP 包数（诊断用，随 stats 刷新）。 */
  packets: number;
  /** 实时链路诊断信息（用于区分 ICE 未通 / 宿主静音 / 浏览器暂停）。 */
  diag: MonitorDiag;
  /** 媒体元素被浏览器暂停（自动播放被拦截）时为 true。 */
  paused: boolean;
  /** 用户手势入口：开始监听指定通道（缺省取第一个可用）。 */
  start: (busId?: string) => Promise<void>;
  /** 停止监听并回收资源。 */
  stop: () => Promise<void>;
  /** 手势内恢复播放（自动播放被拦时点按）。 */
  resume: () => Promise<void>;
}

export interface RemoteConsole {
  state: RemoteState | null;
  status: ConnectionStatus;
  /** 服务端以 close code 4001 吊销设备凭证时为 true。 */
  revoked: boolean;
  /** 手动立即重连（非吊销态）。 */
  reconnect: () => void;
  setSendGain: (sendId: string, gainDb: number) => void;
  setSendMuted: (sendId: string, muted: boolean) => void;
  switchPreset: (presetId: string) => void;
  /** 6.3 网页端无线监听。 */
  monitor: MonitorApi;
}

interface PendingRequest {
  resolve: (ack: AckMessage) => void;
  reject: (err: { code: string; message: string }) => void;
  timer: number;
}

interface DemoActions {
  setSendGain: (sendId: string, gainDb: number) => void;
  setSendMuted: (sendId: string, muted: boolean) => void;
  switchPreset: (presetId: string) => void;
  startMonitor: (busId?: string) => Promise<void>;
  stopMonitor: () => Promise<void>;
  resumeMonitor: () => Promise<void>;
  reconnect: () => void;
}

/**
 * 在 offer SDP 中为所有 Opus 编码注入 `stereo=1`（SDP munging，业界通行做法）。
 * 缺少它时 Chrome/Safari 的 Opus 解码器按单声道配置，立体声源会被混成单声道。
 */
function forceStereoOpus(sdp: string): string {
  const lines = sdp.split("\r\n");
  const opusPts = new Set<string>();
  for (const line of lines) {
    const m = line.match(/^a=rtpmap:(\d+) opus\/48000/i);
    if (m) opusPts.add(m[1]);
  }
  if (opusPts.size === 0) return sdp;
  for (let i = 0; i < lines.length; i++) {
    const m = lines[i].match(/^a=fmtp:(\d+) (.*)$/);
    if (!m || !opusPts.has(m[1])) continue;
    let params = m[2];
    if (!/(^|;)stereo=1/.test(params)) params += ";stereo=1";
    if (!/(^|;)sprop-stereo=1/.test(params)) params += ";sprop-stereo=1";
    if (!/(^|;)maxaveragebitrate=/.test(params)) params += ";maxaveragebitrate=256000";
    lines[i] = `a=fmtp:${m[1]} ${params}`;
  }
  return lines.join("\r\n");
}

/** 远程控制台连接状态机 + 指令发送 + 无线监听（Phase 6.3）。 */
export function useRemoteConsole(): RemoteConsole {
  const [state, setState] = useState<RemoteState | null>(null);
  const [status, setStatus] = useState<ConnectionStatus>("connecting");
  const [revoked, setRevoked] = useState(false);
  const [monitorStatus, setMonitorStatus] = useState<MonitorStatus>("idle");
  const [monitorError, setMonitorError] = useState<string | null>(null);
  const [availableBuses, setAvailableBuses] = useState<string[]>([]);
  const [monitorPaused, setMonitorPaused] = useState(false);
  const [phonePackets, setPhonePackets] = useState(0);
  const [monitorDiag, setMonitorDiag] = useState<MonitorDiag>({
    connState: "new",
    iceState: "new",
    packets: 0,
    bytes: 0,
    audioLevel: null,
  });

  const wsRef = useRef<WebSocket | null>(null);
  const seqRef = useRef(0);
  const lastMessageAtRef = useRef(performance.now());
  const aliveRef = useRef(true);
  const manualConnectRef = useRef<(() => void) | null>(null);
  const demoActionsRef = useRef<DemoActions | null>(null);

  // ------------------------------------------------------------------
  // 监听（Phase 6.3）内部状态
  // ------------------------------------------------------------------
  const pendingRef = useRef(new Map<number, PendingRequest>());
  const pcRef = useRef<RTCPeerConnection | null>(null);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const peerIdRef = useRef<number | null>(null);
  const busRef = useRef<string | null>(null);
  const monitorActiveRef = useRef(false);
  const remoteSetRef = useRef(false);
  const offerSentRef = useRef(false);
  const pendingAnswerRef = useRef<{ peerId: number; sdp: string } | null>(null);
  const pendingIceRef = useRef<RTCIceCandidateInit[]>([]);
  const pendingLocalIceRef = useRef<RTCIceCandidateInit[]>([]);
  const sessionGenRef = useRef(0);
  const statsTimerRef = useRef<number | undefined>(undefined);
  const concealedRef = useRef<number | null>(null);
  const degradedStreakRef = useRef(0);
  const wakeLockRef = useRef<{ release: () => Promise<void> } | null>(null);

  const clearPendingRequests = useCallback((code: string, message: string) => {
    for (const [, req] of pendingRef.current) {
      window.clearTimeout(req.timer);
      req.reject({ code, message });
    }
    pendingRef.current.clear();
  }, []);

  const setMonStatus = useCallback((next: MonitorStatus) => {
    setMonitorStatus(next);
    if (next === "playing" || next === "idle" || next === "degraded") {
      setMonitorError(null);
    }
  }, []);

  /** 发送并等待 ack（监听信令专用；超时/错误 reject 结构化错误）。 */
  const signal = useCallback((action: string, data: unknown): Promise<AckMessage> => {
    const ws = wsRef.current;
    if (!ws || ws.readyState !== WebSocket.OPEN) {
      return Promise.reject({
        code: "disconnected",
        message: remoteTranslate(getActiveRemoteLocale(), "err.wsNotReady"),
      });
    }
    const seq = ++seqRef.current;
    return new Promise<AckMessage>((resolve, reject) => {
      const timer = window.setTimeout(() => {
        pendingRef.current.delete(seq);
        reject({
          code: "timeout",
          message: remoteTranslate(getActiveRemoteLocale(), "err.signalTimeout", { action }),
        });
      }, SIGNAL_TIMEOUT_MS);
      pendingRef.current.set(seq, { resolve, reject, timer });
      ws.send(controlMessage(seq, action, data));
    });
  }, []);

  /** 发送但不等待应答（ICE 候选 / monitor_stop 等尽力而为消息）。 */
  const sendFire = useCallback((action: string, data: unknown) => {
    const ws = wsRef.current;
    if (!ws || ws.readyState !== WebSocket.OPEN) return;
    ws.send(controlMessage(++seqRef.current, action, data));
  }, []);

  const sendRaw = useCallback((text: string) => {
    const ws = wsRef.current;
    if (!ws || ws.readyState !== WebSocket.OPEN) return;
    ws.send(text);
  }, []);

  // ------------------------------------------------------------------
  // 监听：媒体元素 / Wake Lock / stats 巡检
  // ------------------------------------------------------------------
  const ensureAudio = useCallback(() => {
    if (!audioRef.current) {
      const audio = document.createElement("audio");
      audio.autoplay = true;
      audio.muted = false;
      audio.volume = 1;
      audio.setAttribute("playsinline", "");
      audio.style.display = "none";
      // 必须挂载进 DOM：Android Chrome 对游离的 `new Audio()` 播放 WebRTC MediaStream
      // 存在静默无声的已知兼容问题。
      document.body.appendChild(audio);
      audioRef.current = audio;
    }
    return audioRef.current;
  }, []);

  const acquireWakeLock = useCallback(async () => {
    try {
      const nav = navigator as Navigator & {
        wakeLock?: { request: (type: "screen") => Promise<{ release: () => Promise<void> }> };
      };
      // S3-5：API 不可用或被回收时仅静默降级，不承诺绕过锁屏限制。
      wakeLockRef.current = nav.wakeLock ? await nav.wakeLock.request("screen") : null;
    } catch {
      wakeLockRef.current = null;
    }
  }, []);

  const releaseWakeLock = useCallback(() => {
    const lock = wakeLockRef.current;
    wakeLockRef.current = null;
    if (lock) {
      lock.release().catch(() => undefined);
    }
  }, []);

  /** 刷新在 setRemoteDescription 前到达并缓存的服务端 ICE 候选。 */
  const flushPendingIce = useCallback(async (pc: RTCPeerConnection) => {
    const queued = pendingIceRef.current;
    if (queued.length === 0) return;
    pendingIceRef.current = [];
    for (const candidate of queued) {
      try {
        await pc.addIceCandidate(candidate);
      } catch {
        // 单个候选失败忽略，不影响其他候选
      }
    }
  }, []);

  /** 应用 answer（校验 peer_id，含 answer 先于 localDescription/ack 到达的乱序缓存）。 */
  const applyAnswer = useCallback(
    async (peerId: number, sdp: string) => {
      if (peerIdRef.current !== null && peerId !== peerIdRef.current) {
        return;
      }
      const pc = pcRef.current;
      if (!pc || pc.signalingState !== "have-local-offer") {
        pendingAnswerRef.current = { peerId, sdp };
        return;
      }
      if (remoteSetRef.current) return;
      remoteSetRef.current = true;
      pendingAnswerRef.current = null;
      try {
        await pc.setRemoteDescription({ type: "answer", sdp });
        await flushPendingIce(pc);
        // iOS/移动浏览器：手势链可能已断，再次尝试 play()，被拦截时立刻标记 paused 提示点按播放。
        const audio = ensureAudio();
        try {
          await audio.play();
          setMonitorPaused(false);
        } catch {
          setMonitorPaused(true);
        }
      } catch {
        remoteSetRef.current = false;
      }
    },
    [ensureAudio, flushPendingIce],
  );

  const startStats = useCallback(
    (gen: number) => {
      if (statsTimerRef.current !== undefined) return;
      concealedRef.current = null;
      degradedStreakRef.current = 0;
      let zeroPacketTicks = 0;
      statsTimerRef.current = window.setInterval(async () => {
        if (sessionGenRef.current !== gen) return;
        const pc = pcRef.current;
        if (!pc) return;
        try {
          const report = await pc.getStats();
          if (sessionGenRef.current !== gen) return;
          let concealed: number | null = null;
          let packets = 0;
          let bytes = 0;
          let audioLevel: number | null = null;
          report.forEach((entry) => {
            if (entry.type === "inbound-rtp" && (entry.kind === "audio" || entry.mediaType === "audio")) {
              concealed = entry.concealedSamples ?? 0;
              packets = entry.packetsReceived ?? 0;
              bytes = entry.bytesReceived ?? 0;
              if (typeof entry.audioLevel === "number") {
                audioLevel = entry.audioLevel;
              }
            }
          });
          setPhonePackets(packets);
          setMonitorDiag({
            connState: pc.connectionState,
            iceState: pc.iceConnectionState,
            packets,
            bytes,
            audioLevel,
          });
          setMonitorPaused(audioRef.current?.paused ?? false);
          if (packets > 0) {
            zeroPacketTicks = 0;
            if (concealed != null) {
              if (concealedRef.current != null && concealed > concealedRef.current) {
                degradedStreakRef.current += 1;
              } else {
                degradedStreakRef.current = 0;
              }
              concealedRef.current = concealed;
              // S3-6：连续超阈值标记 degraded，不自动切诊断通道。
              setMonStatus(degradedStreakRef.current >= DEGRADED_STREAK ? "degraded" : "playing");
            } else {
              setMonStatus("playing");
            }
          } else {
            zeroPacketTicks += 1;
            if (zeroPacketTicks >= 8 && pc.connectionState !== "connected") {
              setMonitorError(
                remoteTranslate(getActiveRemoteLocale(), "err.udpFailed", {
                  ice: pc.iceConnectionState,
                }),
              );
              setMonStatus("failed");
            }
          }
        } catch {
          // 连接可能已关闭，忽略本次采样。
        }
      }, MONITOR_STATS_INTERVAL_MS);
    },
    [setMonStatus],
  );

  const stopStats = useCallback(() => {
    if (statsTimerRef.current !== undefined) {
      window.clearInterval(statsTimerRef.current);
      statsTimerRef.current = undefined;
    }
  }, []);

  /** 关闭本地 PeerConnection 与媒体元素（保留 bus 选择以便自动恢复）。 */
  const teardownPeer = useCallback(() => {
    sessionGenRef.current += 1;
    stopStats();
    remoteSetRef.current = false;
    offerSentRef.current = false;
    pendingAnswerRef.current = null;
    pendingIceRef.current = [];
    pendingLocalIceRef.current = [];
    peerIdRef.current = null;
    if (pcRef.current) {
      try {
        pcRef.current.close();
      } catch {
        // 忽略关闭异常
      }
      pcRef.current = null;
    }
    if (audioRef.current) {
      try {
        audioRef.current.pause();
      } catch {
        // 忽略暂停异常
      }
      audioRef.current.srcObject = null;
    }
    setMonitorPaused(false);
    setPhonePackets(0);
    setMonitorDiag({
      connState: "closed",
      iceState: "closed",
      packets: 0,
      bytes: 0,
      audioLevel: null,
    });
    delete (window as unknown as Record<string, unknown>).__monitor;
    releaseWakeLock();
  }, [releaseWakeLock, stopStats]);

  /** 建立监听会话（monitor_start → offer → answer）；通过 sessionGenRef 防并发与停止竞态。 */
  const establish = useCallback(
    async (busId: string) => {
      teardownPeer();
      const gen = sessionGenRef.current;
      const isStale = () => !aliveRef.current || sessionGenRef.current !== gen;
      setMonStatus("connecting");
      let localPc: RTCPeerConnection | null = null;
      try {
        const ack = await signal("monitor_start", {
          bus_id: busId,
          client_request_id: `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
        });
        if (isStale()) return;
        const peerId = ack.peer_id;
        if (peerId == null) {
          throw { code: "monitor_internal", message: "monitor_start 响应缺少 peer_id" };
        }
        peerIdRef.current = peerId;

        const pc = new RTCPeerConnection({ iceServers: [] }); // 仅 host candidates
        localPc = pc;
        pcRef.current = pc;
        remoteSetRef.current = false;
        pc.addTransceiver("audio", { direction: "recvonly" });
        pc.ontrack = ({ track, streams }) => {
          if (isStale()) return;
          const audio = ensureAudio();
          audio.srcObject = streams[0] ?? new MediaStream([track]);
          audio
            .play()
            .then(() => {
              if (!isStale()) setMonitorPaused(false);
            })
            .catch(() => {
              // 移动浏览器自动播放拦截：立即展示“点按播放”恢复按钮，不假装正在发声。
              if (!isStale()) setMonitorPaused(true);
            });
          // 注意：ontrack 在解析 SDP answer 时即触发，不代表 UDP 媒体已连通；
          // 保持 connecting，等 startStats 确认收到真实 RTP 包后再切为 playing。
        };
        pc.onconnectionstatechange = () => {
          if (isStale()) return;
          if (pc.connectionState === "failed") {
            setMonitorError(
              remoteTranslate(getActiveRemoteLocale(), "err.linkFailed"),
            );
            setMonStatus("failed");
          }
        };
        pc.onicecandidate = ({ candidate }) => {
          if (isStale()) return;
          if (candidate && peerIdRef.current === peerId) {
            const init = candidate.toJSON();
            // 必须在 webrtc_offer 发送完成之后再推送本地 ICE 候选，避免服务端尚未建 PC 时乱序到达。
            if (offerSentRef.current) {
              sendRaw(
                controlMessage(++seqRef.current, "webrtc_ice_candidate", {
                  peer_id: peerId,
                  candidate: init,
                }),
              );
            } else {
              pendingLocalIceRef.current.push(init);
            }
          }
        };

        const offer = await pc.createOffer();
        if (isStale()) {
          pc.close();
          return;
        }
        // SDP 改写（关键）：Chrome 的 Opus 解码器按「本地 offer」的 fmtp 配置
        // 声道数，无视 answer 里的 stereo=1。浏览器 offer 默认不带 stereo，
        // 不改写则远端立体声流会被解码成单声道。
        const sdpWithStereo = forceStereoOpus(offer.sdp ?? "");
        await pc.setLocalDescription({ type: "offer", sdp: sdpWithStereo });
        if (isStale()) {
          pc.close();
          return;
        }
        if (pendingAnswerRef.current && pendingAnswerRef.current.peerId === peerId) {
          const cached = pendingAnswerRef.current;
          pendingAnswerRef.current = null;
          await applyAnswer(cached.peerId, cached.sdp);
        }
        const localSdp = pc.localDescription?.sdp ?? sdpWithStereo;
        await signal("webrtc_offer", { peer_id: peerId, sdp: localSdp });
        if (isStale()) {
          pc.close();
          return;
        }
        offerSentRef.current = true;
        if (pendingLocalIceRef.current.length > 0 && peerIdRef.current === peerId) {
          const queued = pendingLocalIceRef.current;
          pendingLocalIceRef.current = [];
          for (const init of queued) {
            sendRaw(
              controlMessage(++seqRef.current, "webrtc_ice_candidate", {
                peer_id: peerId,
                candidate: init,
              }),
            );
          }
        }
        if (!remoteSetRef.current && pendingAnswerRef.current?.peerId === peerId) {
          const cached = pendingAnswerRef.current;
          pendingAnswerRef.current = null;
          await applyAnswer(cached.peerId, cached.sdp);
        }
        monitorActiveRef.current = true;
        startStats(gen);
        // 诊断挂钩：供自动化测试读取 PC 与音频元素（不影响正常功能）
        (window as unknown as Record<string, unknown>).__monitor = {
          pc,
          getAudio: () => audioRef.current,
        };
        await acquireWakeLock();
      } catch (err) {
        if (isStale()) {
          try {
            localPc?.close();
          } catch {
            // 忽略关闭异常
          }
          return;
        }
        const { code, message } = err as { code?: string; message?: string };
        teardownPeer();
        if (code === "permission_required") {
          setMonStatus("permission_required");
        } else {
          setMonitorError(
            message ?? remoteTranslate(getActiveRemoteLocale(), "err.monitorFailed"),
          );
          setMonStatus("failed");
        }
      }
    },
    [
      acquireWakeLock,
      applyAnswer,
      ensureAudio,
      sendRaw,
      setMonStatus,
      signal,
      startStats,
      teardownPeer,
    ],
  );

  /** 停止监听：通知服务端并回收本地资源。 */
  const stopMonitorInternal = useCallback(async () => {
    const peerId = peerIdRef.current;
    teardownPeer();
    monitorActiveRef.current = false;
    busRef.current = null;
    setMonStatus("idle");
    if (peerId != null) {
      try {
        await signal("monitor_stop", { peer_id: peerId });
      } catch {
        // 连接可能已断：服务端会随连接回收，忽略。
      }
    }
  }, [setMonStatus, signal, teardownPeer]);

  // ------------------------------------------------------------------
  // 连接生命周期
  // ------------------------------------------------------------------
  useEffect(() => {
    aliveRef.current = true;

    if (import.meta.env.DEV) {
      const demo = new URLSearchParams(window.location.search).get("demo");
      if (demo === "1" || demo === "stopped" || demo === "connecting" || demo === "revoked") {
        let disposed = false;
        let controller: { dispose: () => void } | null = null;
        void import("./devMock").then(({ startDevMock }) => {
          if (disposed || !aliveRef.current) return;
          const ctrl = startDevMock(demo, {
            setState,
            setStatus,
            setRevoked,
            setAvailableBuses,
            setMonitorStatus,
            setMonitorError,
            setMonitorPaused,
            setPhonePackets,
            setMonitorDiag,
            onMeterFrame: (entries) => meterStore.update(entries),
            onMeterClear: () => meterStore.clear(),
          });
          controller = ctrl;
          demoActionsRef.current = ctrl;
          manualConnectRef.current = () => ctrl.reconnect();
        });
        return () => {
          disposed = true;
          aliveRef.current = false;
          demoActionsRef.current = null;
          manualConnectRef.current = null;
          controller?.dispose();
          meterStore.clear();
        };
      }
    }

    let attempt = 0;
    let ws: WebSocket | null = null;
    let reconnectTimer: number | undefined;

    const connect = () => {
      if (!aliveRef.current) return;
      if (reconnectTimer !== undefined) {
        window.clearTimeout(reconnectTimer);
        reconnectTimer = undefined;
      }
      if (wsRef.current && wsRef.current.readyState <= WebSocket.OPEN) {
        const prev = wsRef.current;
        wsRef.current = null;
        try {
          prev.close();
        } catch {
          // 忽略关闭异常
        }
      }
      setRevoked(false);
      setStatus(attempt === 0 ? "connecting" : "reconnecting");
      const wsProto = location.protocol === "https:" ? "wss:" : "ws:";
      const socket = new WebSocket(`${wsProto}//${location.host}/ws`);
      socket.binaryType = "arraybuffer";
      ws = socket;
      wsRef.current = socket;

      socket.onopen = () => {
        if (wsRef.current !== socket) return;
        attempt = 0;
        lastMessageAtRef.current = performance.now();
        setRevoked(false);
        setStatus("connected");
        // S3-4：回前台/网络切换恢复——有监听意图时自动重新协商。
        if (monitorActiveRef.current && busRef.current) {
          setMonStatus("reconnecting");
          void establish(busRef.current);
        }
      };
      socket.onmessage = (event) => {
        if (wsRef.current !== socket) return;
        lastMessageAtRef.current = performance.now();
        if (event.data instanceof ArrayBuffer) {
          meterStore.update(parseMeterFrame(event.data));
        } else if (typeof event.data === "string") {
          try {
            const message = JSON.parse(event.data) as Record<string, unknown>;
            if (message.event === "initial_state" && message.data) {
              const next = message.data as RemoteState;
              setState(next);
              setAvailableBuses(next.monitor_available ?? []);
              // 可监听通道消失（引擎停止/路由变更）：结束本地会话。
              if (
                busRef.current &&
                !(next.monitor_available ?? []).includes(busRef.current)
              ) {
                void stopMonitorInternal();
              }
            } else if (message.event === "webrtc_answer") {
              const data = (message as unknown as { data: { peer_id: number; sdp: string } }).data;
              void applyAnswer(data.peer_id, data.sdp);
            } else if (message.event === "webrtc_ice_candidate") {
              const data = (
                message as unknown as { data: { peer_id: number; candidate: RTCIceCandidateInit } }
              ).data;
              if (peerIdRef.current !== null && data.peer_id !== peerIdRef.current) {
                return;
              }
              if (remoteSetRef.current && pcRef.current) {
                pcRef.current.addIceCandidate(data.candidate).catch(() => undefined);
              } else {
                pendingIceRef.current.push(data.candidate);
              }
            } else if (typeof message.seq === "number") {
              const seq = message.seq as number;
              const pending = pendingRef.current.get(seq);
              if (pending) {
                pendingRef.current.delete(seq);
                window.clearTimeout(pending.timer);
                const ack = message as unknown as AckMessage;
                if (ack.error) {
                  pending.reject({
                    code: ack.code ?? "rejected",
                    message: ack.message ?? ack.error,
                  });
                } else {
                  pending.resolve(ack);
                }
              }
            }
          } catch {
            // 非 JSON 消息忽略
          }
        }
      };
      socket.onclose = (event) => {
        if (wsRef.current !== socket) return;
        wsRef.current = null;
        clearPendingRequests("disconnected", "控制连接已断开");
        meterStore.clear();
        if (!aliveRef.current) return;
        // 4001 表示设备已被桌面端吊销/忘记：停止无意义重连。
        if (event.code === 4001) {
          teardownPeer();
          monitorActiveRef.current = false;
          setRevoked(true);
          setStatus("disconnected");
          setMonStatus("permission_required");
          return;
        }
        setStatus("reconnecting");
        // 监听会话随服务端连接回收，标记重连等待 onopen 自动恢复。
        if (monitorActiveRef.current) {
          teardownPeer();
          setMonStatus("reconnecting");
        }
        const delay = Math.min(RECONNECT_MAX_MS, RECONNECT_BASE_MS * 2 ** attempt);
        attempt += 1;
        reconnectTimer = window.setTimeout(connect, delay);
      };
      socket.onerror = () => {
        if (wsRef.current !== socket) return;
        // onerror 后必然 onclose，由 onclose 负责重连。
        try {
          socket.close();
        } catch {
          // 忽略关闭异常
        }
      };
    };

    manualConnectRef.current = () => {
      attempt = 0;
      connect();
    };
    connect();

    // 心跳：超过超时无任何消息（30Hz meter 帧常驻）则强制重连。
    const heartbeat = window.setInterval(() => {
      const current = wsRef.current;
      if (
        current &&
        current.readyState === WebSocket.OPEN &&
        performance.now() - lastMessageAtRef.current > HEARTBEAT_TIMEOUT_MS
      ) {
        try {
          current.close();
        } catch {
          // 忽略关闭异常
        }
      }
    }, HEARTBEAT_CHECK_INTERVAL_MS);

    // S3-4：回前台恢复（Wake Lock 重取 + 必要时重新协商）。
    const onVisibility = () => {
      if (document.visibilityState !== "visible") return;
      if (monitorActiveRef.current && busRef.current) {
        const pc = pcRef.current;
        // PC 已断或媒体元素停摆时重新协商；否则仅补 Wake Lock。
        if (!pc || pc.connectionState === "failed" || pc.connectionState === "closed") {
          void establish(busRef.current);
        } else {
          void acquireWakeLock();
        }
      }
    };
    document.addEventListener("visibilitychange", onVisibility);

    return () => {
      aliveRef.current = false;
      manualConnectRef.current = null;
      window.clearInterval(heartbeat);
      document.removeEventListener("visibilitychange", onVisibility);
      if (reconnectTimer !== undefined) window.clearTimeout(reconnectTimer);
      clearPendingRequests("unmounted", "组件已卸载");
      meterStore.clear();
      teardownPeer();
      if (audioRef.current) {
        audioRef.current.remove();
        audioRef.current = null;
      }
      monitorActiveRef.current = false;
      busRef.current = null;
      const current = wsRef.current ?? ws;
      wsRef.current = null;
      try {
        current?.close();
      } catch {
        // 忽略关闭异常
      }
    };
    // establish/stopMonitorInternal 为 useCallback 稳定引用（依赖均为 ref）。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const setSendGain = useCallback(
    (sendId: string, gainDb: number) => {
      if (demoActionsRef.current) {
        demoActionsRef.current.setSendGain(sendId, gainDb);
        return;
      }
      sendFire("set_send_gain", { send_id: sendId, gain_db: gainDb });
    },
    [sendFire],
  );
  const setSendMuted = useCallback(
    (sendId: string, muted: boolean) => {
      if (demoActionsRef.current) {
        demoActionsRef.current.setSendMuted(sendId, muted);
        return;
      }
      sendFire("set_send_muted", { send_id: sendId, muted });
    },
    [sendFire],
  );
  const switchPreset = useCallback(
    (presetId: string) => {
      if (demoActionsRef.current) {
        demoActionsRef.current.switchPreset(presetId);
        return;
      }
      sendFire("switch_preset", { preset_id: presetId });
    },
    [sendFire],
  );

  const startMonitor = useCallback(
    async (busId?: string) => {
      if (demoActionsRef.current) {
        await demoActionsRef.current.startMonitor(busId);
        return;
      }
      const target = busId ?? availableBuses[0] ?? null;
      if (!target) {
        setMonitorError(
          remoteTranslate(getActiveRemoteLocale(), "err.noBus"),
        );
        setMonStatus("failed");
        return;
      }
      // 在同步点击手势内预先创建 Audio 元素并解除静音，提高移动浏览器自动播放成功率。
      const audio = ensureAudio();
      audio.muted = false;
      busRef.current = target;
      await establish(target);
    },
    [availableBuses, ensureAudio, establish, setMonStatus],
  );

  const stopMonitor = useCallback(async () => {
    if (demoActionsRef.current) {
      await demoActionsRef.current.stopMonitor();
      return;
    }
    await stopMonitorInternal();
  }, [stopMonitorInternal]);

  /** 手势内恢复播放（自动播放被浏览器拦截时的兜底）。 */
  const resumeMonitor = useCallback(async () => {
    if (demoActionsRef.current) {
      await demoActionsRef.current.resumeMonitor();
      return;
    }
    const audio = ensureAudio();
    try {
      await audio.play();
      setMonitorPaused(false);
    } catch {
      // 仍被拦截则保持提示
    }
  }, [ensureAudio]);

  const reconnect = useCallback(() => {
    manualConnectRef.current?.();
  }, []);

  return {
    state,
    status,
    revoked,
    reconnect,
    setSendGain,
    setSendMuted,
    switchPreset,
    monitor: {
      status: monitorStatus,
      availableBuses,
      error: monitorError,
      packets: phonePackets,
      diag: monitorDiag,
      paused: monitorPaused,
      start: startMonitor,
      stop: stopMonitor,
      resume: resumeMonitor,
    },
  };
}
