// 远程控制台协议层（与 app-service/src/web_server/ws.rs 严格对齐）。
// 协议冻结文档：Doc/Web控制台/2026-08-31-Web控制台DTO与可信设备模型冻结.md §1。

export interface Source {
  id: string;
  kind: string;
  display_name: string;
  endpoint_id: string | null;
  process_id: number | null;
}

export interface OutputChannel {
  id: string;
  display_name: string;
}

export interface ExternalOutput {
  id: string;
  endpoint_id: string;
  display_name: string;
  kind: string;
}

export interface Send {
  send_id: string;
  source: string | null;
  output_channel: string | null;
  external_output: string | null;
  gain_db: number;
  muted: boolean;
  enabled: boolean;
  channel_map: Array<[number, number]>;
}

export interface PresetBrief {
  id: string;
  name: string;
}

/** `initial_state` 全量快照。 */
export interface RemoteState {
  state_revision: number;
  engine_status: string;
  sample_rate: number;
  sources: Source[];
  output_channels: OutputChannel[];
  external_outputs: ExternalOutput[];
  sends: Send[];
  /** 6.3：当前可监听的输出通道 id 列表（引擎运行时非空）。 */
  monitor_available?: string[];
  /** 当前激活的场景预设 ID。 */
  active_preset_id?: string;
  /** 可切换的场景预设列表。 */
  presets?: PresetBrief[];
}

/** 6.3 监听连接状态机（任务书 S3-2 六态）。 */
export type MonitorStatus =
  | "idle"
  | "connecting"
  | "playing"
  | "degraded"
  | "reconnecting"
  | "permission_required"
  | "failed";

/** 服务端下行 `webrtc_answer` 事件负载。 */
export interface WebRtcAnswerEvent {
  event: "webrtc_answer";
  data: { peer_id: number; sdp: string };
}

/** 服务端下行 `webrtc_ice_candidate` 事件负载。 */
export interface WebRtcIceEvent {
  event: "webrtc_ice_candidate";
  data: { peer_id: number; candidate: RTCIceCandidateInit };
}

/** 服务端 ack/error 响应（含监听信令的结构化 `code`）。 */
export interface AckMessage {
  seq: number;
  ack?: string;
  error?: string;
  code?: string;
  message?: string;
  peer_id?: number;
}

/** 一条二进制 meter 帧内的节点读数（dBFS）。 */
export interface MeterEntry {
  id: string;
  peak_db: number;
  rms_db: number;
}

const TEXT_DECODER = new TextDecoder();

/**
 * 解析二进制 meter 帧（帧类型 0x01）：
 * `0x01 | N(u8) | ts(u32 LE) | (len(u8) | id | peak dBFS f32 LE | rms dBFS f32 LE) × N`
 */
export function parseMeterFrame(buffer: ArrayBuffer): MeterEntry[] {
  const view = new DataView(buffer);
  if (view.byteLength < 6 || view.getUint8(0) !== 0x01) return [];
  const count = view.getUint8(1);
  const entries: MeterEntry[] = [];
  let offset = 6;
  for (let i = 0; i < count; i++) {
    if (offset + 1 > view.byteLength) break;
    const len = view.getUint8(offset++);
    if (offset + len + 8 > view.byteLength) break;
    const id = TEXT_DECODER.decode(new Uint8Array(buffer, offset, len));
    offset += len;
    const rawPeak = view.getFloat32(offset, true);
    offset += 4;
    const rawRms = view.getFloat32(offset, true);
    offset += 4;
    const peak_db = Number.isFinite(rawPeak) ? rawPeak : -120;
    const rms_db = Number.isFinite(rawRms) ? rawRms : -120;
    entries.push({ id, peak_db, rms_db });
  }
  return entries;
}

/** 构建一条上行控制消息（服务器回含相同 seq 的 ack/error）。 */
export function controlMessage(seq: number, action: string, data: unknown): string {
  return JSON.stringify({ seq, action, data });
}

export const MIN_GAIN_DB = -60;
export const MAX_GAIN_DB = 12;

/**
 * 推子位置（0..1）→ 分贝（与引擎 `audio-core` 及桌面端 `-60..+12 dB` 权威范围对齐）：
 * P∈[0,0.75] → −60+80P；P∈(0.75,1] → 48(P−0.75)。
 */
export function faderPosToDb(pos: number): number {
  const p = Math.min(1, Math.max(0, pos));
  return p <= 0.75 ? -60 + 80 * p : 48 * (p - 0.75);
}

/** 分贝 → 推子位置（faderPosToDb 的逆函数，与引擎/桌面端钳制 −60..+12 dB）。 */
export function dbToFaderPos(db: number): number {
  const clamped = Math.min(MAX_GAIN_DB, Math.max(MIN_GAIN_DB, db));
  if (clamped <= 0) return clamped === MIN_GAIN_DB ? 0 : (clamped + 60) / 80;
  return 0.75 + clamped / 48;
}
