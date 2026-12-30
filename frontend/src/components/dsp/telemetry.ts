import type { DspProbeFrame, DspTelemetrySnapshot } from "../../types";

export const TELEMETRY_BINS = 64;
export const TELEMETRY_HISTORY_MAX = 220; // 约 2.2 秒 @ 10 ms/块

export interface DspTelemetryStore {
  active: boolean;
  spectrumPreDb: Float32Array;
  spectrumPostDb: Float32Array;
  history: DspProbeFrame[];
  latestFrame: DspProbeFrame | null;
  listeners: Set<() => void>;
}

export function createTelemetryStore(): DspTelemetryStore {
  const spectrumPreDb = new Float32Array(TELEMETRY_BINS);
  const spectrumPostDb = new Float32Array(TELEMETRY_BINS);
  spectrumPreDb.fill(-80);
  spectrumPostDb.fill(-80);
  return {
    active: false,
    spectrumPreDb,
    spectrumPostDb,
    history: [],
    latestFrame: null,
    listeners: new Set(),
  };
}

export function resetTelemetryStore(store: DspTelemetryStore): void {
  store.active = false;
  store.spectrumPreDb.fill(-80);
  store.spectrumPostDb.fill(-80);
  store.history = [];
  store.latestFrame = null;
  notifyTelemetryListeners(store);
}

export function applyTelemetrySnapshot(
  store: DspTelemetryStore,
  snap: DspTelemetrySnapshot,
): void {
  store.active = snap.active;
  if (!snap.active) {
    // 非活跃态柔和清空频谱与历史，避免界面停留在陈旧峰值
    store.spectrumPreDb.fill(-80);
    store.spectrumPostDb.fill(-80);
    store.history = [];
    store.latestFrame = null;
    notifyTelemetryListeners(store);
    return;
  }

  if (snap.spectrum_pre_db.length === TELEMETRY_BINS) {
    for (let i = 0; i < TELEMETRY_BINS; i++) {
      store.spectrumPreDb[i] = snap.spectrum_pre_db[i];
    }
  }
  if (snap.spectrum_post_db.length === TELEMETRY_BINS) {
    for (let i = 0; i < TELEMETRY_BINS; i++) {
      store.spectrumPostDb[i] = snap.spectrum_post_db[i];
    }
  }
  if (snap.frames.length > 0) {
    for (const f of snap.frames) {
      store.history.push(f);
    }
    if (store.history.length > TELEMETRY_HISTORY_MAX) {
      store.history.splice(0, store.history.length - TELEMETRY_HISTORY_MAX);
    }
    store.latestFrame = snap.frames[snap.frames.length - 1];
  }
  notifyTelemetryListeners(store);
}

export function subscribeTelemetry(
  store: DspTelemetryStore,
  listener: () => void,
): () => void {
  store.listeners.add(listener);
  return () => {
    store.listeners.delete(listener);
  };
}

function notifyTelemetryListeners(store: DspTelemetryStore): void {
  for (const listener of store.listeners) {
    listener();
  }
}

export interface CanvasTheme {
  isDark: boolean;
  primary: string;
  primaryRgb: string;
  textMain: string;
  textSecondary: string;
  textMuted: string;
  border: string;
  canvasBg: string;
  cardBg: string;
  warnRgb: string;
  dangerRgb: string;
}

export function readCanvasTheme(): CanvasTheme {
  const root = document.documentElement;
  const isDark = root.getAttribute("data-theme") === "dark";
  const styles = getComputedStyle(root);
  const pick = (name: string, fallback: string) =>
    styles.getPropertyValue(name).trim() || fallback;
  return {
    isDark,
    primary: pick("--primary", isDark ? "#24c4ae" : "#0f9d8a"),
    primaryRgb: isDark ? "36, 196, 174" : "15, 157, 138",
    textMain: pick("--text-main", isDark ? "#f5f5f7" : "#1d1d1f"),
    textSecondary: pick("--text-secondary", isDark ? "#a1a1a6" : "#6e6e73"),
    textMuted: pick("--text-muted", isDark ? "#7e7e85" : "#8e8e93"),
    border: pick(
      "--border-light",
      isDark ? "rgba(255,255,255,0.08)" : "rgba(0,0,0,0.07)",
    ),
    canvasBg: pick("--bg-canvas", isDark ? "#161618" : "#f5f5f7"),
    cardBg: pick("--bg-card-solid", isDark ? "#242428" : "#ffffff"),
    warnRgb: isDark ? "251, 191, 36" : "217, 119, 6",
    dangerRgb: isDark ? "255, 84, 73" : "220, 38, 38",
  };
}

/** 同步 canvas 物理像素尺寸到 DPR，返回逻辑 CSS 宽高。 */
export function syncCanvasSize(
  canvas: HTMLCanvasElement,
): { width: number; height: number; ctx: CanvasRenderingContext2D } | null {
  const rect = canvas.getBoundingClientRect();
  const width = Math.max(1, Math.round(rect.width));
  const height = Math.max(1, Math.round(rect.height));
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  const targetW = Math.round(width * dpr);
  const targetH = Math.round(height * dpr);
  if (canvas.width !== targetW || canvas.height !== targetH) {
    canvas.width = targetW;
    canvas.height = targetH;
  }
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  return { width, height, ctx };
}
