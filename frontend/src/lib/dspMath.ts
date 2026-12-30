import type {
  CompressorConfig,
  EqBandConfig,
  EqConfig,
  HpfConfig,
  NodeDspConfig,
} from "../types";

export const DSP_SAMPLE_RATE = 48_000;
export const EQ_MIN_HZ = 20;
export const EQ_MAX_HZ = 20_000;
export const EQ_MIN_DB = -18;
export const EQ_MAX_DB = 18;

const BUTTERWORTH_4_Q1 = 0.541196100146197;
const BUTTERWORTH_4_Q2 = 1.3065629648763766;

export interface BiquadCoeffs {
  b0: number;
  b1: number;
  b2: number;
  a1: number;
  a2: number;
}

export function createDefaultEq(): EqConfig {
  return {
    enabled: false,
    bands: [
      { enabled: true, kind: "low_shelf", freq_hz: 80, gain_db: 0, q: 0.707 },
      { enabled: true, kind: "peak", freq_hz: 250, gain_db: 0, q: 1.0 },
      { enabled: true, kind: "peak", freq_hz: 1000, gain_db: 0, q: 1.0 },
      { enabled: true, kind: "peak", freq_hz: 4000, gain_db: 0, q: 1.0 },
      { enabled: true, kind: "high_shelf", freq_hz: 10000, gain_db: 0, q: 0.707 },
    ],
  };
}

export function createDefaultNodeDsp(): NodeDspConfig {
  return {
    enabled: false,
    hpf: {
      enabled: false,
      freq_hz: 80,
      slope_db: 24,
    },
    denoise: {
      enabled: false,
      strength: 1.0,
    },
    gate: {
      enabled: false,
      threshold_db: -42,
      attack_ms: 3,
      hold_ms: 60,
      release_ms: 150,
      range_db: -36,
    },
    eq: createDefaultEq(),
    compressor: {
      enabled: false,
      threshold_db: -18,
      ratio: 3,
      attack_ms: 8,
      release_ms: 120,
      makeup_db: 0,
      knee_db: 6,
      limiter_enabled: true,
      limiter_ceiling_db: -0.5,
    },
  };
}

export function normalizeNodeDsp(dsp?: NodeDspConfig | null): NodeDspConfig {
  if (!dsp) return createDefaultNodeDsp();
  const base = createDefaultNodeDsp();
  return {
    enabled: dsp.enabled,
    hpf: { ...base.hpf, ...dsp.hpf },
    denoise: { ...base.denoise, ...dsp.denoise },
    gate: { ...base.gate, ...dsp.gate },
    eq: {
      enabled: dsp.eq?.enabled ?? base.eq.enabled,
      bands: [
        { ...base.eq.bands[0], ...dsp.eq?.bands?.[0] },
        { ...base.eq.bands[1], ...dsp.eq?.bands?.[1] },
        { ...base.eq.bands[2], ...dsp.eq?.bands?.[2] },
        { ...base.eq.bands[3], ...dsp.eq?.bands?.[3] },
        { ...base.eq.bands[4], ...dsp.eq?.bands?.[4] },
      ],
    },
    compressor: { ...base.compressor, ...dsp.compressor },
  };
}

export function cloneNodeDsp(dsp: NodeDspConfig): NodeDspConfig {
  return {
    enabled: dsp.enabled,
    hpf: { ...dsp.hpf },
    denoise: { ...dsp.denoise },
    gate: { ...dsp.gate },
    eq: {
      enabled: dsp.eq.enabled,
      bands: [
        { ...dsp.eq.bands[0] },
        { ...dsp.eq.bands[1] },
        { ...dsp.eq.bands[2] },
        { ...dsp.eq.bands[3] },
        { ...dsp.eq.bands[4] },
      ],
    },
    compressor: { ...dsp.compressor },
  };
}

export function isDspActive(dsp?: NodeDspConfig | null): boolean {
  if (!dsp || !dsp.enabled) return false;
  return (
    dsp.hpf.enabled ||
    dsp.denoise.enabled ||
    dsp.gate.enabled ||
    dsp.eq.enabled ||
    dsp.compressor.enabled
  );
}

export function dspAddedLatencyMs(dsp?: NodeDspConfig | null): number {
  return dsp && dsp.enabled && dsp.denoise.enabled ? 10 : 0;
}

export function dspActiveStagesSummary(
  dsp?: NodeDspConfig | null,
  locale: "zh-CN" | "en" | "ja" = "zh-CN",
): string {
  if (!dsp || !isDspActive(dsp)) {
    if (locale === "en") return "FX bypassed (0 ms added latency)";
    if (locale === "ja") return "FX オフ（追加遅延 0 ms）";
    return "FX 未启用（0 ms 新增延迟）";
  }
  const labels = {
    hpf: "HPF",
    denoise: "RNNoise",
    gate: "Gate",
    eq: "EQ",
    comp: "Comp/Lim",
  };
  const parts: string[] = [];
  if (dsp.hpf.enabled) parts.push(labels.hpf);
  if (dsp.denoise.enabled) parts.push(labels.denoise);
  if (dsp.gate.enabled) parts.push(labels.gate);
  if (dsp.eq.enabled) parts.push(labels.eq);
  if (dsp.compressor.enabled) parts.push(labels.comp);
  const latency = dspAddedLatencyMs(dsp);
  return locale === "en"
    ? `FX: ${parts.join(" · ")} (+${latency} ms)`
    : `FX: ${parts.join(" · ")}（+${latency} ms）`;
}

export function flattenEq(dsp: NodeDspConfig): NodeDspConfig {
  const next = cloneNodeDsp(dsp);
  next.eq.bands.forEach((b) => {
    b.gain_db = 0;
  });
  return next;
}

export interface DspTemplate {
  id: string;
  label: string;
  desc: string;
  latencyMs: 0 | 10;
  build: () => NodeDspConfig;
}

export const DSP_TEMPLATES: DspTemplate[] = [
  {
    id: "clean_voice",
    label: "纯净人声",
    desc: "90 Hz 低切 + 噪声门 + 轻度 EQ 与压缩",
    latencyMs: 0,
    build: () => {
      const cfg = createDefaultNodeDsp();
      cfg.enabled = true;
      cfg.hpf = { enabled: true, freq_hz: 90, slope_db: 24 };
      cfg.gate = {
        enabled: true,
        threshold_db: -44,
        attack_ms: 3,
        hold_ms: 80,
        release_ms: 160,
        range_db: -36,
      };
      cfg.eq = {
        enabled: true,
        bands: [
          { enabled: true, kind: "low_shelf", freq_hz: 95, gain_db: -2, q: 0.707 },
          { enabled: true, kind: "peak", freq_hz: 320, gain_db: -2.5, q: 1.4 },
          { enabled: true, kind: "peak", freq_hz: 1200, gain_db: 0, q: 1.0 },
          { enabled: true, kind: "peak", freq_hz: 3600, gain_db: 2.5, q: 1.2 },
          { enabled: true, kind: "high_shelf", freq_hz: 9000, gain_db: 1.5, q: 0.707 },
        ],
      };
      cfg.compressor = {
        enabled: true,
        threshold_db: -20,
        ratio: 3.0,
        attack_ms: 8,
        release_ms: 120,
        makeup_db: 2,
        knee_db: 6,
        limiter_enabled: true,
        limiter_ceiling_db: -0.5,
      };
      return cfg;
    },
  },
  {
    id: "strong_denoise_voice",
    label: "强力降噪人声",
    desc: "在纯净人声基础上叠加 RNNoise AI 降噪",
    latencyMs: 10,
    build: () => {
      const cfg = DSP_TEMPLATES[0].build();
      cfg.denoise = { enabled: true, strength: 0.85 };
      cfg.gate.threshold_db = -48;
      cfg.gate.range_db = -42;
      return cfg;
    },
  },
  {
    id: "anti_clip",
    label: "防爆麦限幅",
    desc: "仅开启压缩与软限幅防削波，不含低切",
    latencyMs: 0,
    build: () => {
      const cfg = createDefaultNodeDsp();
      cfg.enabled = true;
      cfg.compressor = {
        enabled: true,
        threshold_db: -14,
        ratio: 4.0,
        attack_ms: 4,
        release_ms: 90,
        makeup_db: 0,
        knee_db: 4,
        limiter_enabled: true,
        limiter_ceiling_db: -0.5,
      };
      return cfg;
    },
  },
  {
    id: "headphone_vocal",
    label: "耳机清晰人声",
    desc: "轻微削减低频浑浊，提亮人声清晰度频段",
    latencyMs: 0,
    build: () => {
      const cfg = createDefaultNodeDsp();
      cfg.enabled = true;
      cfg.eq = {
        enabled: true,
        bands: [
          { enabled: true, kind: "low_shelf", freq_hz: 80, gain_db: -1.5, q: 0.707 },
          { enabled: true, kind: "peak", freq_hz: 280, gain_db: -2, q: 1.2 },
          { enabled: true, kind: "peak", freq_hz: 1500, gain_db: 1.5, q: 1.1 },
          { enabled: true, kind: "peak", freq_hz: 3800, gain_db: 3, q: 1.4 },
          { enabled: true, kind: "high_shelf", freq_hz: 10000, gain_db: 1.5, q: 0.707 },
        ],
      };
      return cfg;
    },
  },
  {
    id: "bass_boost",
    label: "低音增强",
    desc: "抬升低频氛围感并轻微修饰高音细节",
    latencyMs: 0,
    build: () => {
      const cfg = createDefaultNodeDsp();
      cfg.enabled = true;
      cfg.eq = {
        enabled: true,
        bands: [
          { enabled: true, kind: "low_shelf", freq_hz: 90, gain_db: 5, q: 0.707 },
          { enabled: true, kind: "peak", freq_hz: 220, gain_db: 1.5, q: 1.2 },
          { enabled: true, kind: "peak", freq_hz: 800, gain_db: -1, q: 1.0 },
          { enabled: true, kind: "peak", freq_hz: 4000, gain_db: 1, q: 1.0 },
          { enabled: true, kind: "high_shelf", freq_hz: 10000, gain_db: 1.5, q: 0.707 },
        ],
      };
      return cfg;
    },
  },
];

// ---------- RBJ 双二阶频响曲线计算（与 audio-core/src/dsp.rs 一致） ----------

function identityCoeffs(): BiquadCoeffs {
  return { b0: 1, b1: 0, b2: 0, a1: 0, a2: 0 };
}

export function highPassCoeffs(
  sampleRate: number,
  freqHz: number,
  q: number,
): BiquadCoeffs {
  const freq = Math.min(Math.max(freqHz, 10), sampleRate * 0.48);
  const safeQ = Math.max(q, 0.05);
  const omega = (2 * Math.PI * freq) / sampleRate;
  const cosW = Math.cos(omega);
  const alpha = Math.sin(omega) / (2 * safeQ);
  const invA0 = 1 / (1 + alpha);
  return {
    b0: ((1 + cosW) * 0.5) * invA0,
    b1: -(1 + cosW) * invA0,
    b2: ((1 + cosW) * 0.5) * invA0,
    a1: -2 * cosW * invA0,
    a2: (1 - alpha) * invA0,
  };
}

export function eqBandCoeffs(
  band: EqBandConfig,
  sampleRate = DSP_SAMPLE_RATE,
): BiquadCoeffs {
  if (!band.enabled || Math.abs(band.gain_db) < 1e-4) {
    return identityCoeffs();
  }
  const freq = Math.min(Math.max(band.freq_hz, 10), sampleRate * 0.48);
  const q = Math.max(band.q, 0.05);
  const a = Math.pow(10, band.gain_db / 40);
  const omega = (2 * Math.PI * freq) / sampleRate;
  const cosW = Math.cos(omega);
  const alpha = Math.sin(omega) / (2 * q);

  if (band.kind === "peak") {
    const invA0 = 1 / (1 + alpha / a);
    return {
      b0: (1 + alpha * a) * invA0,
      b1: -2 * cosW * invA0,
      b2: (1 - alpha * a) * invA0,
      a1: -2 * cosW * invA0,
      a2: (1 - alpha / a) * invA0,
    };
  }

  const twoSqrtAAlpha = 2 * Math.sqrt(a) * alpha;
  if (band.kind === "low_shelf") {
    const a0 = (a + 1) + (a - 1) * cosW + twoSqrtAAlpha;
    const invA0 = 1 / a0;
    return {
      b0: a * ((a + 1) - (a - 1) * cosW + twoSqrtAAlpha) * invA0,
      b1: 2 * a * ((a - 1) - (a + 1) * cosW) * invA0,
      b2: a * ((a + 1) - (a - 1) * cosW - twoSqrtAAlpha) * invA0,
      a1: -2 * ((a - 1) + (a + 1) * cosW) * invA0,
      a2: ((a + 1) + (a - 1) * cosW - twoSqrtAAlpha) * invA0,
    };
  }

  const a0 = (a + 1) - (a - 1) * cosW + twoSqrtAAlpha;
  const invA0 = 1 / a0;
  return {
    b0: a * ((a + 1) + (a - 1) * cosW + twoSqrtAAlpha) * invA0,
    b1: -2 * a * ((a - 1) + (a + 1) * cosW) * invA0,
    b2: a * ((a + 1) + (a - 1) * cosW - twoSqrtAAlpha) * invA0,
    a1: 2 * ((a - 1) - (a + 1) * cosW) * invA0,
    a2: ((a + 1) - (a - 1) * cosW - twoSqrtAAlpha) * invA0,
  };
}

export function biquadMagnitudeDb(
  coeffs: BiquadCoeffs,
  freqHz: number,
  sampleRate = DSP_SAMPLE_RATE,
): number {
  const w = (2 * Math.PI * freqHz) / sampleRate;
  const cos1 = Math.cos(w);
  const sin1 = Math.sin(w);
  const cos2 = Math.cos(2 * w);
  const sin2 = Math.sin(2 * w);

  const numRe = coeffs.b0 + coeffs.b1 * cos1 + coeffs.b2 * cos2;
  const numIm = -coeffs.b1 * sin1 - coeffs.b2 * sin2;
  const denRe = 1 + coeffs.a1 * cos1 + coeffs.a2 * cos2;
  const denIm = -coeffs.a1 * sin1 - coeffs.a2 * sin2;

  const numMagSq = numRe * numRe + numIm * numIm;
  const denMagSq = Math.max(denRe * denRe + denIm * denIm, 1e-18);
  const mag = Math.sqrt(numMagSq / denMagSq);
  return 20 * Math.log10(Math.max(mag, 1e-9));
}

export function evaluateHpfDb(
  hpf: HpfConfig,
  freqHz: number,
  sampleRate = DSP_SAMPLE_RATE,
): number {
  if (!hpf.enabled) return 0;
  if (hpf.slope_db === 24) {
    return (
      biquadMagnitudeDb(highPassCoeffs(sampleRate, hpf.freq_hz, BUTTERWORTH_4_Q1), freqHz, sampleRate) +
      biquadMagnitudeDb(highPassCoeffs(sampleRate, hpf.freq_hz, BUTTERWORTH_4_Q2), freqHz, sampleRate)
    );
  }
  return biquadMagnitudeDb(
    highPassCoeffs(sampleRate, hpf.freq_hz, Math.SQRT1_2),
    freqHz,
    sampleRate,
  );
}

export function evaluateEqBandDb(
  band: EqBandConfig,
  freqHz: number,
  sampleRate = DSP_SAMPLE_RATE,
): number {
  if (!band.enabled || Math.abs(band.gain_db) < 1e-4) return 0;
  return biquadMagnitudeDb(eqBandCoeffs(band, sampleRate), freqHz, sampleRate);
}

export function evaluateTotalResponseDb(
  dsp: NodeDspConfig,
  freqHz: number,
  sampleRate = DSP_SAMPLE_RATE,
): number {
  let db = 0;
  if (dsp.hpf.enabled) {
    db += evaluateHpfDb(dsp.hpf, freqHz, sampleRate);
  }
  if (dsp.eq.enabled) {
    for (const band of dsp.eq.bands) {
      db += evaluateEqBandDb(band, freqHz, sampleRate);
    }
  }
  return db;
}

// ---------- SVG 对数频率坐标换算 ----------

export function freqToRatio(freqHz: number): number {
  const f = Math.min(Math.max(freqHz, EQ_MIN_HZ), EQ_MAX_HZ);
  return Math.log(f / EQ_MIN_HZ) / Math.log(EQ_MAX_HZ / EQ_MIN_HZ);
}

export function ratioToFreq(ratio: number): number {
  const t = Math.min(Math.max(ratio, 0), 1);
  return EQ_MIN_HZ * Math.pow(EQ_MAX_HZ / EQ_MIN_HZ, t);
}

export function dbToRatio(db: number): number {
  const clamped = Math.min(Math.max(db, EQ_MIN_DB), EQ_MAX_DB);
  return (EQ_MAX_DB - clamped) / (EQ_MAX_DB - EQ_MIN_DB);
}

export function ratioToDb(ratio: number): number {
  const t = Math.min(Math.max(ratio, 0), 1);
  return EQ_MAX_DB - t * (EQ_MAX_DB - EQ_MIN_DB);
}

export function formatFreq(freqHz: number): string {
  if (freqHz >= 1000) {
    const khz = freqHz / 1000;
    return `${khz >= 10 ? khz.toFixed(0) : khz.toFixed(1)} kHz`;
  }
  return `${Math.round(freqHz)} Hz`;
}

// ---------- 电平换算与压缩传输函数（与 audio-core/src/dsp.rs 一致） ----------

export function linToDb(lin: number, floorDb = -80): number {
  if (!Number.isFinite(lin) || lin <= 0) return floorDb;
  return Math.max(20 * Math.log10(lin), floorDb);
}

export function dbToLin(db: number): number {
  return Math.pow(10, db / 20);
}

/** 将 dBFS 线性映射到感知振幅区间 [0, 1]，默认底噪 -72 dBFS。 */
export function dbToPerceptual(db: number, floorDb = -72): number {
  if (!Number.isFinite(db)) return 0;
  return Math.min(Math.max((db - floorDb) / -floorDb, 0), 1);
}

/** 将线性峰值/RMS 映射到感知振幅区间 [0, 1]，便于清晰观察 -50 dB 级底噪。 */
export function perceptualAmp(lin: number, floorDb = -72): number {
  if (!Number.isFinite(lin) || lin <= 0) return 0;
  return dbToPerceptual(linToDb(lin, floorDb), floorDb);
}

/** 稳态压缩增益衰减计算（与 Rust `CompressorProcessor::target_gain_reduction_db` 一致）。 */
export function evaluateCompressorGrDb(
  comp: CompressorConfig,
  inputDb: number,
): number {
  const ratio = Math.max(comp.ratio, 1);
  if (ratio <= 1.001) return 0;
  const slope = 1 - 1 / ratio;
  const knee = Math.max(comp.knee_db, 0);
  const diff = inputDb - comp.threshold_db;
  const halfKnee = knee * 0.5;
  if (knee > 0 && diff > -halfKnee && diff < halfKnee) {
    const x = diff + halfKnee;
    return -slope * (x * x) / (2 * knee);
  }
  if (diff > 0) {
    return -slope * diff;
  }
  return 0;
}

/** 稳态压缩 + 补偿增益 + 软限幅（`0.85 * ceiling` tanh 拐点）输出电平。 */
export function evaluateCompressorOutputDb(
  comp: CompressorConfig,
  inputDb: number,
): number {
  let outDb = inputDb + evaluateCompressorGrDb(comp, inputDb) + comp.makeup_db;
  if (comp.limiter_enabled) {
    const ceiling = dbToLin(comp.limiter_ceiling_db);
    const knee = ceiling * 0.85;
    let lin = dbToLin(outDb);
    if (lin > knee) {
      const headroom = Math.max(ceiling - knee, 1e-6);
      lin = knee + headroom * Math.tanh((lin - knee) / headroom);
      outDb = linToDb(lin, -80);
    }
  }
  return outDb;
}
