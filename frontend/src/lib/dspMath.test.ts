import { describe, expect, it } from "vitest";
import {
  createDefaultNodeDsp,
  dspActiveStagesSummary,
  dspAddedLatencyMs,
  DSP_TEMPLATES,
  evaluateCompressorGrDb,
  evaluateCompressorOutputDb,
  evaluateEqBandDb,
  evaluateHpfDb,
  freqToRatio,
  isDspActive,
  perceptualAmp,
  dbToPerceptual,
  ratioToFreq,
} from "./dspMath";

describe("dspMath", () => {
  it("reports 0 ms when only zero-latency modules are enabled and 10 ms with denoise", () => {
    const cfg = createDefaultNodeDsp();
    expect(isDspActive(cfg)).toBe(false);
    expect(dspAddedLatencyMs(cfg)).toBe(0);

    cfg.enabled = true;
    cfg.hpf.enabled = true;
    cfg.eq.enabled = true;
    expect(isDspActive(cfg)).toBe(true);
    expect(dspAddedLatencyMs(cfg)).toBe(0);

    cfg.denoise.enabled = true;
    expect(dspAddedLatencyMs(cfg)).toBe(10);
  });

  it("matches expected peaking EQ and HPF frequency responses", () => {
    const cfg = createDefaultNodeDsp();
    const peakGain = evaluateEqBandDb(
      { enabled: true, kind: "peak", freq_hz: 1000, gain_db: 9, q: 1.0 },
      1000,
    );
    expect(peakGain).toBeGreaterThan(8.8);
    expect(peakGain).toBeLessThan(9.2);

    const hpfCut = evaluateHpfDb(
      { ...cfg.hpf, enabled: true, freq_hz: 200, slope_db: 24 },
      40,
    );
    expect(hpfCut).toBeLessThan(-25);

    const hpfPass = evaluateHpfDb(
      { ...cfg.hpf, enabled: true, freq_hz: 200, slope_db: 24 },
      2000,
    );
    expect(Math.abs(hpfPass)).toBeLessThan(0.2);
  });

  it("round-trips log frequency ratios and provides valid templates", () => {
    for (const f of [20, 80, 250, 1000, 4000, 10000, 20000]) {
      const recovered = ratioToFreq(freqToRatio(f));
      expect(Math.abs(recovered - f) / f).toBeLessThan(0.001);
    }
    expect(DSP_TEMPLATES.length).toBe(5);
    const denoiseTpl = DSP_TEMPLATES.find((t) => t.id === "strong_denoise_voice")!;
    expect(dspAddedLatencyMs(denoiseTpl.build())).toBe(10);
    const antiClip = DSP_TEMPLATES.find((t) => t.id === "anti_clip")!;
    expect(antiClip.build().hpf.enabled).toBe(false);
  });

  it("evaluates compressor soft-knee GR, limiter ceiling, and perceptual scale", () => {
    const cfg = createDefaultNodeDsp();
    cfg.compressor.enabled = true;
    cfg.compressor.threshold_db = -20;
    cfg.compressor.ratio = 4;
    cfg.compressor.knee_db = 0;
    cfg.compressor.makeup_db = 0;
    cfg.compressor.limiter_enabled = false;

    expect(evaluateCompressorGrDb(cfg.compressor, -30)).toBe(0);
    expect(evaluateCompressorGrDb(cfg.compressor, -8)).toBeCloseTo(-9, 3);
    expect(evaluateCompressorOutputDb(cfg.compressor, -8)).toBeCloseTo(-17, 3);

    // 软拐点区间内应产生平滑衰减
    cfg.compressor.knee_db = 6;
    const kneeGr = evaluateCompressorGrDb(cfg.compressor, -20);
    expect(kneeGr).toBeLessThan(0);
    expect(kneeGr).toBeGreaterThan(-2);

    // 软限幅在 +12 dB 输入下应收敛于 ceiling (-0.5 dB) 以下
    cfg.compressor.makeup_db = 20;
    cfg.compressor.limiter_enabled = true;
    cfg.compressor.limiter_ceiling_db = -0.5;
    expect(evaluateCompressorOutputDb(cfg.compressor, 0)).toBeLessThanOrEqual(-0.49);

    // 感知对数映射让 -50 dB 底噪仍有清晰可见幅度
    expect(dbToPerceptual(-72)).toBe(0);
    expect(dbToPerceptual(0)).toBe(1);
    expect(perceptualAmp(Math.pow(10, -50 / 20))).toBeGreaterThan(0.28);
  });

  it("formats FX active stages summary with English pro-audio terms across locales", () => {
    const cfg = createDefaultNodeDsp();
    expect(dspActiveStagesSummary(cfg, "zh-CN")).toBe("FX 未启用（0 ms 新增延迟）");
    expect(dspActiveStagesSummary(cfg, "en")).toBe("FX bypassed (0 ms added latency)");
    expect(dspActiveStagesSummary(cfg, "ja")).toBe("FX オフ（追加遅延 0 ms）");

    cfg.enabled = true;
    cfg.hpf.enabled = true;
    cfg.denoise.enabled = true;
    cfg.gate.enabled = true;
    cfg.eq.enabled = true;
    cfg.compressor.enabled = true;

    expect(dspActiveStagesSummary(cfg, "zh-CN")).toBe(
      "FX: HPF · RNNoise · Gate · EQ · Comp/Lim（+10 ms）",
    );
    expect(dspActiveStagesSummary(cfg, "en")).toBe(
      "FX: HPF · RNNoise · Gate · EQ · Comp/Lim (+10 ms)",
    );
    expect(dspActiveStagesSummary(cfg, "ja")).toBe(
      "FX: HPF · RNNoise · Gate · EQ · Comp/Lim（+10 ms）",
    );
  });
});
