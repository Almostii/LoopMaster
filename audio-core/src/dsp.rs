//! 节点原生轻量 DSP 实时处理器。
//!
//! 严格按标准调音台顺序串行处理：
//! `HPF 低切 (0 ms) -> [可选] RNNoise 语音降噪 (+10 ms) -> 噪声门 (0 ms) -> 5 段参数 EQ (0 ms) -> 压缩与软限幅 (0 ms)`。
//!
//! 实时安全约束：
//! - 热更新只更新滤波器系数/动态参数并保留内部延迟线与包络状态，不爆音、不堆分配；
//! - `DenoiseProcessor` 仅在 `denoise.enabled == true` 时惰性分配 `Box<DenoiseState>`；
//! - 滤波器系数与状态采用 `f64` Direct Form II Transposed，块尾冲洗次正规数（< 1e-24）。

use std::f64::consts::{FRAC_1_SQRT_2, PI};
use std::fmt;

use nnnoiseless::DenoiseState;

use crate::dsp_config::{
    CompressorConfig, DenoiseConfig, EqBandConfig, EqBandKind, EqConfig, HpfConfig, NodeDspConfig,
    NoiseGateConfig, DSP_EQ_BAND_COUNT,
};
use crate::dsp_probe::{DspProbeFrame, DspProbeProducer};

const DENORMAL_THRESHOLD: f64 = 1.0e-24;
const BUTTERWORTH_4_Q1: f64 = 0.541_196_100_146_197;
const BUTTERWORTH_4_Q2: f64 = 1.306_562_964_876_376_6;
const RNNOISE_SCALE: f32 = 32_768.0;
const RNNOISE_INV_SCALE: f32 = 1.0 / 32_768.0;

#[inline]
fn db_to_lin_f64(db: f64) -> f64 {
    10.0_f64.powf(db * 0.05)
}

#[inline]
fn lin_to_db_f64(lin: f64) -> f64 {
    20.0 * lin.max(1.0e-9).log10()
}

#[inline]
fn time_coeff_ms(sample_rate: f64, time_ms: f64) -> f64 {
    if time_ms <= 0.0 || sample_rate <= 0.0 {
        0.0
    } else {
        (-1.0 / (time_ms * 0.001 * sample_rate)).exp()
    }
}

/// 单次遍历计算交错块的峰值与 RMS（仅统计 L/R 主声道）。
#[inline]
fn block_peak_rms(samples: &[f32], channels: usize) -> (f32, f32) {
    if channels == 0 || samples.is_empty() {
        return (0.0, 0.0);
    }
    let ch_count = channels.min(2);
    let mut peak = 0.0_f32;
    let mut sum_sq = 0.0_f64;
    let mut count = 0usize;
    for frame in samples.chunks_exact(channels) {
        for &s in frame.iter().take(ch_count) {
            let v = if s.is_finite() { s } else { 0.0 };
            let a = v.abs();
            if a > peak {
                peak = a;
            }
            let vd = v as f64;
            sum_sq += vd * vd;
            count += 1;
        }
    }
    let rms = if count > 0 {
        (sum_sq / (count as f64)).sqrt() as f32
    } else {
        0.0
    };
    (peak, rms)
}

/// 归一化双二阶滤波器系数（a0 已归一为 1.0）。
#[derive(Clone, Copy, Debug)]
struct BiquadCoeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl BiquadCoeffs {
    const fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }

    fn high_pass(sample_rate: f64, freq_hz: f64, q: f64) -> Self {
        let freq = freq_hz.clamp(10.0, sample_rate * 0.48);
        let q = q.max(0.05);
        let omega = 2.0 * PI * freq / sample_rate;
        let cos_w = omega.cos();
        let alpha = omega.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        let inv_a0 = 1.0 / a0;
        let b1 = -(1.0 + cos_w);
        Self {
            b0: ((1.0 + cos_w) * 0.5) * inv_a0,
            b1: b1 * inv_a0,
            b2: ((1.0 + cos_w) * 0.5) * inv_a0,
            a1: (-2.0 * cos_w) * inv_a0,
            a2: (1.0 - alpha) * inv_a0,
        }
    }

    fn peaking(sample_rate: f64, freq_hz: f64, q: f64, gain_db: f64) -> Self {
        if gain_db.abs() < 1.0e-4 {
            return Self::identity();
        }
        let freq = freq_hz.clamp(10.0, sample_rate * 0.48);
        let q = q.max(0.05);
        let a = 10.0_f64.powf(gain_db / 40.0);
        let omega = 2.0 * PI * freq / sample_rate;
        let cos_w = omega.cos();
        let alpha = omega.sin() / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        let inv_a0 = 1.0 / a0;
        Self {
            b0: (1.0 + alpha * a) * inv_a0,
            b1: (-2.0 * cos_w) * inv_a0,
            b2: (1.0 - alpha * a) * inv_a0,
            a1: (-2.0 * cos_w) * inv_a0,
            a2: (1.0 - alpha / a) * inv_a0,
        }
    }

    fn low_shelf(sample_rate: f64, freq_hz: f64, q: f64, gain_db: f64) -> Self {
        if gain_db.abs() < 1.0e-4 {
            return Self::identity();
        }
        let freq = freq_hz.clamp(10.0, sample_rate * 0.48);
        let q = q.max(0.05);
        let a = 10.0_f64.powf(gain_db / 40.0);
        let omega = 2.0 * PI * freq / sample_rate;
        let cos_w = omega.cos();
        let alpha = omega.sin() / (2.0 * q);
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        let a0 = (a + 1.0) + (a - 1.0) * cos_w + two_sqrt_a_alpha;
        let inv_a0 = 1.0 / a0;
        Self {
            b0: (a * ((a + 1.0) - (a - 1.0) * cos_w + two_sqrt_a_alpha)) * inv_a0,
            b1: (2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w)) * inv_a0,
            b2: (a * ((a + 1.0) - (a - 1.0) * cos_w - two_sqrt_a_alpha)) * inv_a0,
            a1: (-2.0 * ((a - 1.0) + (a + 1.0) * cos_w)) * inv_a0,
            a2: ((a + 1.0) + (a - 1.0) * cos_w - two_sqrt_a_alpha) * inv_a0,
        }
    }

    fn high_shelf(sample_rate: f64, freq_hz: f64, q: f64, gain_db: f64) -> Self {
        if gain_db.abs() < 1.0e-4 {
            return Self::identity();
        }
        let freq = freq_hz.clamp(10.0, sample_rate * 0.48);
        let q = q.max(0.05);
        let a = 10.0_f64.powf(gain_db / 40.0);
        let omega = 2.0 * PI * freq / sample_rate;
        let cos_w = omega.cos();
        let alpha = omega.sin() / (2.0 * q);
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        let a0 = (a + 1.0) - (a - 1.0) * cos_w + two_sqrt_a_alpha;
        let inv_a0 = 1.0 / a0;
        Self {
            b0: (a * ((a + 1.0) + (a - 1.0) * cos_w + two_sqrt_a_alpha)) * inv_a0,
            b1: (-2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w)) * inv_a0,
            b2: (a * ((a + 1.0) + (a - 1.0) * cos_w - two_sqrt_a_alpha)) * inv_a0,
            a1: (2.0 * ((a - 1.0) - (a + 1.0) * cos_w)) * inv_a0,
            a2: ((a + 1.0) - (a - 1.0) * cos_w - two_sqrt_a_alpha) * inv_a0,
        }
    }
}

/// 立体声 Direct Form II Transposed 双二阶滤波器。
#[derive(Clone, Debug)]
struct StereoBiquad {
    coeffs: BiquadCoeffs,
    z1: [f64; 2],
    z2: [f64; 2],
}

impl StereoBiquad {
    fn new(coeffs: BiquadCoeffs) -> Self {
        Self {
            coeffs,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    fn set_coeffs(&mut self, coeffs: BiquadCoeffs) {
        self.coeffs = coeffs;
    }

    fn reset(&mut self) {
        self.z1 = [0.0; 2];
        self.z2 = [0.0; 2];
    }

    #[inline]
    fn tick(&mut self, ch: usize, x: f64) -> f64 {
        let c = self.coeffs;
        let y = c.b0 * x + self.z1[ch];
        self.z1[ch] = c.b1 * x - c.a1 * y + self.z2[ch];
        self.z2[ch] = c.b2 * x - c.a2 * y;
        y
    }

    fn flush_denormals(&mut self) {
        for ch in 0..2 {
            if self.z1[ch].abs() < DENORMAL_THRESHOLD {
                self.z1[ch] = 0.0;
            }
            if self.z2[ch].abs() < DENORMAL_THRESHOLD {
                self.z2[ch] = 0.0;
            }
        }
    }
}

#[derive(Clone, Debug)]
struct HpfProcessor {
    sections: [StereoBiquad; 2],
    slope_db: u8,
    enabled: bool,
}

impl HpfProcessor {
    fn new(cfg: &HpfConfig, sample_rate: f64) -> Self {
        let mut proc = Self {
            sections: [
                StereoBiquad::new(BiquadCoeffs::identity()),
                StereoBiquad::new(BiquadCoeffs::identity()),
            ],
            slope_db: cfg.slope_db,
            enabled: cfg.enabled,
        };
        proc.apply_coeffs(cfg, sample_rate);
        proc
    }

    fn apply_coeffs(&mut self, cfg: &HpfConfig, sample_rate: f64) {
        let freq = cfg.freq_hz as f64;
        if cfg.slope_db == 24 {
            self.sections[0].set_coeffs(BiquadCoeffs::high_pass(
                sample_rate,
                freq,
                BUTTERWORTH_4_Q1,
            ));
            self.sections[1].set_coeffs(BiquadCoeffs::high_pass(
                sample_rate,
                freq,
                BUTTERWORTH_4_Q2,
            ));
        } else {
            self.sections[0].set_coeffs(BiquadCoeffs::high_pass(sample_rate, freq, FRAC_1_SQRT_2));
            self.sections[1].set_coeffs(BiquadCoeffs::identity());
        }
        self.slope_db = cfg.slope_db;
    }

    fn update(&mut self, cfg: &HpfConfig, sample_rate: f64, force_reset: bool) {
        if force_reset || (!self.enabled && cfg.enabled) {
            self.sections[0].reset();
            self.sections[1].reset();
        }
        self.enabled = cfg.enabled;
        self.apply_coeffs(cfg, sample_rate);
    }

    fn reset(&mut self) {
        self.sections[0].reset();
        self.sections[1].reset();
    }

    fn process_interleaved(&mut self, samples: &mut [f32], channels: usize) {
        if !self.enabled || channels == 0 {
            return;
        }
        let ch_count = channels.min(2);
        let use_second = self.slope_db == 24;
        for frame in samples.chunks_exact_mut(channels) {
            for (ch, sample) in frame.iter_mut().take(ch_count).enumerate() {
                let mut y = self.sections[0].tick(ch, *sample as f64);
                if use_second {
                    y = self.sections[1].tick(ch, y);
                }
                *sample = y as f32;
            }
        }
        self.sections[0].flush_denormals();
        if use_second {
            self.sections[1].flush_denormals();
        }
    }
}

/// 惰性分配的 RNNoise 双声道状态机（避免未启用时占用堆内存与构造开销）。
struct DenoiseRuntime {
    states: [Box<DenoiseState<'static>>; 2],
    in_buf: [f32; DenoiseState::FRAME_SIZE],
    out_buf: [f32; DenoiseState::FRAME_SIZE],
}

impl DenoiseRuntime {
    fn new() -> Box<Self> {
        Box::new(Self {
            states: [DenoiseState::new(), DenoiseState::new()],
            in_buf: [0.0; DenoiseState::FRAME_SIZE],
            out_buf: [0.0; DenoiseState::FRAME_SIZE],
        })
    }
}

struct DenoiseProcessor {
    runtime: Option<Box<DenoiseRuntime>>,
    enabled: bool,
    strength: f32,
}

impl fmt::Debug for DenoiseProcessor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DenoiseProcessor")
            .field("enabled", &self.enabled)
            .field("strength", &self.strength)
            .field("allocated", &self.runtime.is_some())
            .finish()
    }
}

impl Clone for DenoiseProcessor {
    fn clone(&self) -> Self {
        Self {
            runtime: self.runtime.as_ref().map(|_| DenoiseRuntime::new()),
            enabled: self.enabled,
            strength: self.strength,
        }
    }
}

impl DenoiseProcessor {
    fn new(cfg: &DenoiseConfig, master_enabled: bool) -> Self {
        let runtime = (master_enabled && cfg.enabled).then(DenoiseRuntime::new);
        Self {
            runtime,
            enabled: cfg.enabled,
            strength: cfg.strength.clamp(0.0, 1.0),
        }
    }

    fn update(&mut self, cfg: &DenoiseConfig, master_enabled: bool) {
        self.enabled = cfg.enabled;
        self.strength = cfg.strength.clamp(0.0, 1.0);
        if master_enabled && cfg.enabled {
            if self.runtime.is_none() {
                self.runtime = Some(DenoiseRuntime::new());
            }
        } else {
            self.runtime = None;
        }
    }

    fn reset(&mut self) {
        if self.runtime.is_some() {
            self.runtime = Some(DenoiseRuntime::new());
        }
    }

    fn process_interleaved(&mut self, samples: &mut [f32], channels: usize) -> Option<f32> {
        if !self.enabled || channels == 0 {
            return None;
        }
        let frame_size = DenoiseState::FRAME_SIZE;
        let frames = samples.len() / channels;
        if frames == 0 || !frames.is_multiple_of(frame_size) {
            return None;
        }
        let rt = self.runtime.as_mut()?;
        let wet = self.strength;
        let dry = 1.0 - wet;
        let ch_count = channels.min(2);
        let chunk_samples = frame_size * channels;
        let mut max_vad = 0.0_f32;

        for block in samples.chunks_exact_mut(chunk_samples) {
            for ch in 0..ch_count {
                for i in 0..frame_size {
                    let s = block[i * channels + ch];
                    // RNNoise 期望输入位于 i16 浮点刻度 [-32768.0, 32767.0]。
                    rt.in_buf[i] = (s * RNNOISE_SCALE).clamp(-32_768.0, 32_767.0);
                }
                let vad = rt.states[ch].process_frame(&mut rt.out_buf, &rt.in_buf);
                if vad.is_finite() && vad > max_vad {
                    max_vad = vad;
                }
                for i in 0..frame_size {
                    let idx = i * channels + ch;
                    let denoised = rt.out_buf[i] * RNNOISE_INV_SCALE;
                    block[idx] = block[idx] * dry + denoised * wet;
                }
            }
        }
        Some(max_vad.clamp(0.0, 1.0))
    }
}

#[derive(Clone, Debug)]
struct NoiseGateProcessor {
    enabled: bool,
    open_threshold_lin: f64,
    close_threshold_lin: f64,
    det_attack_coeff: f64,
    det_release_coeff: f64,
    gain_attack_coeff: f64,
    gain_release_coeff: f64,
    hold_samples: usize,
    floor_gain: f64,
    envelope: f64,
    gain: f64,
    hold_remaining: usize,
    is_open: bool,
}

impl NoiseGateProcessor {
    fn new(cfg: &NoiseGateConfig, sample_rate: f64) -> Self {
        let mut proc = Self {
            enabled: cfg.enabled,
            open_threshold_lin: 0.0,
            close_threshold_lin: 0.0,
            det_attack_coeff: time_coeff_ms(sample_rate, 0.5),
            det_release_coeff: time_coeff_ms(sample_rate, 20.0),
            gain_attack_coeff: 0.0,
            gain_release_coeff: 0.0,
            hold_samples: 0,
            floor_gain: 1.0,
            envelope: 0.0,
            gain: 1.0,
            hold_remaining: 0,
            is_open: false,
        };
        proc.apply_params(cfg, sample_rate);
        proc
    }

    fn apply_params(&mut self, cfg: &NoiseGateConfig, sample_rate: f64) {
        let thresh = cfg.threshold_db as f64;
        self.open_threshold_lin = db_to_lin_f64(thresh);
        // 3 dB 滞回避免阈值附近抖动频繁开关门。
        self.close_threshold_lin = db_to_lin_f64(thresh - 3.0);
        self.gain_attack_coeff = time_coeff_ms(sample_rate, cfg.attack_ms as f64);
        self.gain_release_coeff = time_coeff_ms(sample_rate, cfg.release_ms as f64);
        self.hold_samples = ((cfg.hold_ms as f64 * 0.001 * sample_rate).round()).max(0.0) as usize;
        self.floor_gain = db_to_lin_f64(cfg.range_db as f64);
    }

    fn update(&mut self, cfg: &NoiseGateConfig, sample_rate: f64, force_reset: bool) {
        if force_reset || (!self.enabled && cfg.enabled) {
            self.reset();
        }
        self.enabled = cfg.enabled;
        self.apply_params(cfg, sample_rate);
    }

    fn reset(&mut self) {
        self.envelope = 0.0;
        self.gain = 1.0;
        self.hold_remaining = 0;
        self.is_open = false;
    }

    fn process_interleaved(&mut self, samples: &mut [f32], channels: usize) {
        if !self.enabled || channels == 0 {
            return;
        }
        for frame in samples.chunks_exact_mut(channels) {
            let mut peak = 0.0_f64;
            for sample in frame.iter().take(channels.min(2)) {
                peak = peak.max((*sample as f64).abs());
            }
            let det_coeff = if peak > self.envelope {
                self.det_attack_coeff
            } else {
                self.det_release_coeff
            };
            self.envelope = det_coeff * self.envelope + (1.0 - det_coeff) * peak;

            if self.is_open {
                if self.envelope >= self.close_threshold_lin {
                    self.hold_remaining = self.hold_samples;
                } else if self.hold_remaining > 0 {
                    self.hold_remaining -= 1;
                } else {
                    self.is_open = false;
                }
            } else if self.envelope >= self.open_threshold_lin {
                self.is_open = true;
                self.hold_remaining = self.hold_samples;
            }

            let target = if self.is_open { 1.0 } else { self.floor_gain };
            let g_coeff = if target > self.gain {
                self.gain_attack_coeff
            } else {
                self.gain_release_coeff
            };
            self.gain = g_coeff * self.gain + (1.0 - g_coeff) * target;

            let g = self.gain as f32;
            for sample in frame.iter_mut() {
                *sample *= g;
            }
        }
        if self.envelope < DENORMAL_THRESHOLD {
            self.envelope = 0.0;
        }
    }
}

fn band_coeffs(band: &EqBandConfig, sample_rate: f64) -> BiquadCoeffs {
    if !band.enabled || band.gain_db.abs() < 1.0e-4 {
        return BiquadCoeffs::identity();
    }
    let freq = band.freq_hz as f64;
    let q = band.q as f64;
    let gain = band.gain_db as f64;
    match band.kind {
        EqBandKind::LowShelf => BiquadCoeffs::low_shelf(sample_rate, freq, q, gain),
        EqBandKind::Peak => BiquadCoeffs::peaking(sample_rate, freq, q, gain),
        EqBandKind::HighShelf => BiquadCoeffs::high_shelf(sample_rate, freq, q, gain),
    }
}

#[derive(Clone, Debug)]
struct EqProcessor {
    enabled: bool,
    filters: [StereoBiquad; DSP_EQ_BAND_COUNT],
    active: [bool; DSP_EQ_BAND_COUNT],
}

impl EqProcessor {
    fn new(cfg: &EqConfig, sample_rate: f64) -> Self {
        let filters =
            std::array::from_fn(|i| StereoBiquad::new(band_coeffs(&cfg.bands[i], sample_rate)));
        let active =
            std::array::from_fn(|i| cfg.bands[i].enabled && cfg.bands[i].gain_db.abs() >= 1.0e-4);
        Self {
            enabled: cfg.enabled,
            filters,
            active,
        }
    }

    fn update(&mut self, cfg: &EqConfig, sample_rate: f64, force_reset: bool) {
        if force_reset || (!self.enabled && cfg.enabled) {
            self.reset();
        }
        self.enabled = cfg.enabled;
        for i in 0..DSP_EQ_BAND_COUNT {
            let band = &cfg.bands[i];
            let next_active = band.enabled && band.gain_db.abs() >= 1.0e-4;
            if !self.active[i] && next_active {
                self.filters[i].reset();
            }
            self.active[i] = next_active;
            self.filters[i].set_coeffs(band_coeffs(band, sample_rate));
        }
    }

    fn reset(&mut self) {
        for filter in &mut self.filters {
            filter.reset();
        }
    }

    fn process_interleaved(&mut self, samples: &mut [f32], channels: usize) {
        if !self.enabled || channels == 0 {
            return;
        }
        let ch_count = channels.min(2);
        let any_active = self.active.iter().any(|&a| a);
        if !any_active {
            return;
        }
        for frame in samples.chunks_exact_mut(channels) {
            for (ch, sample) in frame.iter_mut().take(ch_count).enumerate() {
                let mut y = *sample as f64;
                for i in 0..DSP_EQ_BAND_COUNT {
                    if self.active[i] {
                        y = self.filters[i].tick(ch, y);
                    }
                }
                *sample = y as f32;
            }
        }
        for i in 0..DSP_EQ_BAND_COUNT {
            if self.active[i] {
                self.filters[i].flush_denormals();
            }
        }
    }
}

#[derive(Clone, Debug)]
struct CompressorProcessor {
    enabled: bool,
    threshold_db: f64,
    ratio: f64,
    knee_db: f64,
    attack_coeff: f64,
    release_coeff: f64,
    makeup_lin: f64,
    limiter_enabled: bool,
    limiter_ceiling_lin: f64,
    gr_db: f64,
}

impl CompressorProcessor {
    fn new(cfg: &CompressorConfig, sample_rate: f64) -> Self {
        let mut proc = Self {
            enabled: cfg.enabled,
            threshold_db: -18.0,
            ratio: 3.0,
            knee_db: 6.0,
            attack_coeff: 0.0,
            release_coeff: 0.0,
            makeup_lin: 1.0,
            limiter_enabled: true,
            limiter_ceiling_lin: db_to_lin_f64(-0.5),
            gr_db: 0.0,
        };
        proc.apply_params(cfg, sample_rate);
        proc
    }

    fn apply_params(&mut self, cfg: &CompressorConfig, sample_rate: f64) {
        self.threshold_db = cfg.threshold_db as f64;
        self.ratio = (cfg.ratio as f64).max(1.0);
        self.knee_db = (cfg.knee_db as f64).max(0.0);
        self.attack_coeff = time_coeff_ms(sample_rate, cfg.attack_ms as f64);
        self.release_coeff = time_coeff_ms(sample_rate, cfg.release_ms as f64);
        self.makeup_lin = db_to_lin_f64(cfg.makeup_db as f64);
        self.limiter_enabled = cfg.limiter_enabled;
        self.limiter_ceiling_lin = db_to_lin_f64(cfg.limiter_ceiling_db as f64);
    }

    fn update(&mut self, cfg: &CompressorConfig, sample_rate: f64, force_reset: bool) {
        if force_reset || (!self.enabled && cfg.enabled) {
            self.gr_db = 0.0;
        }
        self.enabled = cfg.enabled;
        self.apply_params(cfg, sample_rate);
    }

    fn reset(&mut self) {
        self.gr_db = 0.0;
    }

    #[inline]
    fn target_gain_reduction_db(&self, level_db: f64) -> f64 {
        let slope = 1.0 - 1.0 / self.ratio;
        let diff = level_db - self.threshold_db;
        let half_knee = self.knee_db * 0.5;
        if self.knee_db > 0.0 && diff > -half_knee && diff < half_knee {
            let x = diff + half_knee;
            -slope * (x * x) / (2.0 * self.knee_db)
        } else if diff > 0.0 {
            -slope * diff
        } else {
            0.0
        }
    }

    #[inline]
    fn soft_limit_with_flag(&self, x: f64) -> (f64, bool) {
        let ceiling = self.limiter_ceiling_lin;
        let knee = ceiling * 0.85;
        let ax = x.abs();
        if ax <= knee {
            (x, false)
        } else {
            let headroom = (ceiling - knee).max(1.0e-6);
            let shaped = knee + headroom * ((ax - knee) / headroom).tanh();
            (shaped.copysign(x), true)
        }
    }

    fn process_interleaved(&mut self, samples: &mut [f32], channels: usize) -> (f32, bool) {
        if !self.enabled || channels == 0 {
            return (0.0, false);
        }
        let apply_comp = self.ratio > 1.001 || (self.makeup_lin - 1.0).abs() > 1.0e-4;
        let mut min_gr_db = 0.0_f64;
        let mut limiter_active = false;
        for frame in samples.chunks_exact_mut(channels) {
            let mut gain = self.makeup_lin;
            if apply_comp {
                let mut peak = 0.0_f64;
                for sample in frame.iter().take(channels.min(2)) {
                    peak = peak.max((*sample as f64).abs());
                }
                let level_db = lin_to_db_f64(peak);
                let target_gr = self.target_gain_reduction_db(level_db);
                let coeff = if target_gr < self.gr_db {
                    self.attack_coeff
                } else {
                    self.release_coeff
                };
                self.gr_db = coeff * self.gr_db + (1.0 - coeff) * target_gr;
                if self.gr_db < min_gr_db {
                    min_gr_db = self.gr_db;
                }
                gain *= db_to_lin_f64(self.gr_db);
            }
            for sample in frame.iter_mut() {
                let mut y = (*sample as f64) * gain;
                if self.limiter_enabled {
                    let (limited, hit) = self.soft_limit_with_flag(y);
                    y = limited;
                    limiter_active |= hit;
                }
                *sample = y as f32;
            }
        }
        if self.gr_db.abs() < 1.0e-9 {
            self.gr_db = 0.0;
        }
        (min_gr_db.clamp(-40.0, 0.0) as f32, limiter_active)
    }
}

/// 节点 DSP 未启用或总旁路时的零拷贝探针采样，确保弹窗打开即可看到实时频谱与输入波形。
pub fn tap_bypassed_block(samples: &[f32], channels: usize, probe: &mut DspProbeProducer) {
    if channels == 0 || samples.is_empty() {
        return;
    }
    probe.push_mono_pre(samples, channels);
    probe.push_mono_post(samples, channels);
    let (peak, rms) = block_peak_rms(samples, channels);
    let db = lin_to_db_f64(peak as f64).clamp(-80.0, 12.0) as f32;
    probe.push_frame(DspProbeFrame {
        pre_denoise_peak: peak,
        post_denoise_peak: peak,
        pre_denoise_rms: rms,
        post_denoise_rms: rms,
        vad_prob: -1.0,
        gate_open: true,
        gate_gain_db: 0.0,
        comp_in_db: db,
        comp_out_db: db,
        comp_gr_db: 0.0,
        limiter_active: false,
    });
}

/// 节点级串行 DSP 处理器（供 `MixerPlan` 热路径零分配调用）。
#[derive(Clone, Debug)]
pub struct NodeDspProcessor {
    sample_rate: f64,
    config: NodeDspConfig,
    hpf: HpfProcessor,
    denoise: DenoiseProcessor,
    gate: NoiseGateProcessor,
    eq: EqProcessor,
    compressor: CompressorProcessor,
}

impl NodeDspProcessor {
    pub fn new(config: NodeDspConfig, sample_rate: f64) -> Self {
        let hpf = HpfProcessor::new(&config.hpf, sample_rate);
        let denoise = DenoiseProcessor::new(&config.denoise, config.enabled);
        let gate = NoiseGateProcessor::new(&config.gate, sample_rate);
        let eq = EqProcessor::new(&config.eq, sample_rate);
        let compressor = CompressorProcessor::new(&config.compressor, sample_rate);
        Self {
            sample_rate,
            config,
            hpf,
            denoise,
            gate,
            eq,
            compressor,
        }
    }

    pub fn config(&self) -> &NodeDspConfig {
        &self.config
    }

    /// 节点 DSP 当前是否生效（false 时热路径直接跳过零拷贝）。
    pub fn is_active(&self) -> bool {
        self.config.has_active_stage()
    }

    /// 热更新配置：保留活跃滤波器延迟线/包络/RNNoise 状态，避免爆音与重分配。
    pub fn update_config(&mut self, next: NodeDspConfig) {
        let was_master_on = self.config.enabled;
        let master_turning_on = !was_master_on && next.enabled;
        self.hpf
            .update(&next.hpf, self.sample_rate, master_turning_on);
        self.denoise.update(&next.denoise, next.enabled);
        self.gate
            .update(&next.gate, self.sample_rate, master_turning_on);
        self.eq
            .update(&next.eq, self.sample_rate, master_turning_on);
        self.compressor
            .update(&next.compressor, self.sample_rate, master_turning_on);
        self.config = next;
    }

    pub fn reset(&mut self) {
        self.hpf.reset();
        self.denoise.reset();
        self.gate.reset();
        self.eq.reset();
        self.compressor.reset();
    }

    /// 原地处理交错 `f32` 音频块；无生效阶段时直接返回，保持位精确透传。
    pub fn process_interleaved(&mut self, samples: &mut [f32], channels: usize) {
        if !self.is_active() || channels == 0 || samples.is_empty() {
            return;
        }
        self.hpf.process_interleaved(samples, channels);
        let _ = self.denoise.process_interleaved(samples, channels);
        self.gate.process_interleaved(samples, channels);
        self.eq.process_interleaved(samples, channels);
        let _ = self.compressor.process_interleaved(samples, channels);

        for sample in samples.iter_mut() {
            if !sample.is_finite() {
                *sample = 0.0;
            }
        }
    }

    /// 原地处理交错 `f32` 音频块并写入单节点实时遥测探针。
    pub fn process_interleaved_with_probe(
        &mut self,
        samples: &mut [f32],
        channels: usize,
        probe: &mut DspProbeProducer,
    ) {
        if channels == 0 || samples.is_empty() {
            return;
        }
        if !self.is_active() {
            tap_bypassed_block(samples, channels, probe);
            return;
        }

        probe.push_mono_pre(samples, channels);
        self.hpf.process_interleaved(samples, channels);
        let (pre_denoise_peak, pre_denoise_rms) = block_peak_rms(samples, channels);
        let vad_prob = self
            .denoise
            .process_interleaved(samples, channels)
            .unwrap_or(-1.0);
        self.gate.process_interleaved(samples, channels);
        let (post_denoise_peak, post_denoise_rms) = block_peak_rms(samples, channels);
        let gate_open = if self.gate.enabled {
            self.gate.is_open
        } else {
            true
        };
        let gate_gain_db = if self.gate.enabled {
            lin_to_db_f64(self.gate.gain).clamp(-80.0, 0.0) as f32
        } else {
            0.0
        };
        self.eq.process_interleaved(samples, channels);
        // 在 EQ 之后、压缩补偿增益之前采样 post 频谱，确保频谱反映真实 EQ/低切整形曲线。
        probe.push_mono_post(samples, channels);

        let (comp_in_peak, _) = block_peak_rms(samples, channels);
        let comp_in_db = lin_to_db_f64(comp_in_peak as f64).clamp(-80.0, 12.0) as f32;
        let (comp_gr_db, limiter_active) = self.compressor.process_interleaved(samples, channels);

        for sample in samples.iter_mut() {
            if !sample.is_finite() {
                *sample = 0.0;
            }
        }
        let (comp_out_peak, _) = block_peak_rms(samples, channels);
        let comp_out_db = lin_to_db_f64(comp_out_peak as f64).clamp(-80.0, 12.0) as f32;

        probe.push_frame(DspProbeFrame {
            pre_denoise_peak,
            post_denoise_peak,
            pre_denoise_rms,
            post_denoise_rms,
            vad_prob,
            gate_open,
            gate_gain_db,
            comp_in_db,
            comp_out_db,
            comp_gr_db,
            limiter_active,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f64 = 48_000.0;

    fn sine_stereo(freq_hz: f64, amp: f32, frames: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames * 2);
        for n in 0..frames {
            let s = (2.0 * PI * freq_hz * (n as f64) / SR).sin() as f32 * amp;
            out.push(s);
            out.push(s);
        }
        out
    }

    fn rms_db(samples: &[f32], start_frame: usize) -> f64 {
        let slice = &samples[start_frame * 2..];
        let sum_sq: f64 = slice.iter().map(|&s| (s as f64) * (s as f64)).sum();
        let rms = (sum_sq / slice.len() as f64).sqrt();
        lin_to_db_f64(rms)
    }

    #[test]
    fn master_bypass_is_bit_exact_passthrough() {
        let mut cfg = NodeDspConfig {
            enabled: false,
            ..Default::default()
        };
        cfg.hpf.enabled = true;
        cfg.eq.enabled = true;
        cfg.eq.bands[2].gain_db = 12.0;

        let mut proc = NodeDspProcessor::new(cfg, SR);
        let original = sine_stereo(1000.0, 0.5, 480);
        let mut buf = original.clone();
        proc.process_interleaved(&mut buf, 2);
        assert_eq!(buf, original);
    }

    #[test]
    fn hpf_attenuates_low_end_and_preserves_high_end() {
        let mut cfg = NodeDspConfig {
            enabled: true,
            ..Default::default()
        };
        cfg.hpf.enabled = true;
        cfg.hpf.freq_hz = 200.0;
        cfg.hpf.slope_db = 24;

        let mut proc = NodeDspProcessor::new(cfg, SR);
        let mut low = sine_stereo(40.0, 0.5, 9600);
        let low_in_db = rms_db(&low, 4800);
        proc.process_interleaved(&mut low, 2);
        let low_out_db = rms_db(&low, 4800);
        assert!(
            low_in_db - low_out_db > 20.0,
            "expected >20dB attenuation at 40Hz, got {}dB",
            low_in_db - low_out_db
        );

        proc.reset();
        let mut high = sine_stereo(2000.0, 0.5, 4800);
        let high_in_db = rms_db(&high, 2400);
        proc.process_interleaved(&mut high, 2);
        let high_out_db = rms_db(&high, 2400);
        assert!(
            (high_out_db - high_in_db).abs() < 0.5,
            "expected <0.5dB drift at 2kHz, got {}dB",
            high_out_db - high_in_db
        );
    }

    #[test]
    fn eq_peaking_and_shelves_match_target_gain() {
        let mut cfg = NodeDspConfig {
            enabled: true,
            ..Default::default()
        };
        cfg.eq.enabled = true;
        cfg.eq.bands[2].freq_hz = 1000.0;
        cfg.eq.bands[2].gain_db = 12.0;
        cfg.eq.bands[2].q = 1.0;

        let mut proc = NodeDspProcessor::new(cfg.clone(), SR);
        let mut mid = sine_stereo(1000.0, 0.1, 4800);
        let mid_in = rms_db(&mid, 2400);
        proc.process_interleaved(&mut mid, 2);
        let mid_delta = rms_db(&mid, 2400) - mid_in;
        assert!(
            (mid_delta - 12.0).abs() < 0.6,
            "peak gain delta={mid_delta}"
        );

        proc.reset();
        let mut bass = sine_stereo(100.0, 0.1, 4800);
        let bass_in = rms_db(&bass, 2400);
        proc.process_interleaved(&mut bass, 2);
        let bass_delta = rms_db(&bass, 2400) - bass_in;
        assert!(bass_delta.abs() < 0.6, "off-band delta={bass_delta}");

        // Low shelf +6 dB @ 100 Hz measured at 30 Hz
        cfg.eq.bands[2].gain_db = 0.0;
        cfg.eq.bands[0].freq_hz = 100.0;
        cfg.eq.bands[0].gain_db = 6.0;
        proc.update_config(cfg.clone());
        proc.reset();
        let mut sub = sine_stereo(30.0, 0.1, 9600);
        let sub_in = rms_db(&sub, 4800);
        proc.process_interleaved(&mut sub, 2);
        let sub_delta = rms_db(&sub, 4800) - sub_in;
        assert!((sub_delta - 6.0).abs() < 1.0, "low shelf delta={sub_delta}");

        // High shelf -6 dB @ 4000 Hz measured at 14 kHz
        cfg.eq.bands[0].gain_db = 0.0;
        cfg.eq.bands[4].freq_hz = 4000.0;
        cfg.eq.bands[4].gain_db = -6.0;
        proc.update_config(cfg);
        proc.reset();
        let mut air = sine_stereo(14_000.0, 0.2, 4800);
        let air_in = rms_db(&air, 2400);
        proc.process_interleaved(&mut air, 2);
        let air_delta = rms_db(&air, 2400) - air_in;
        assert!(
            (air_delta + 6.0).abs() < 1.0,
            "high shelf delta={air_delta}"
        );
    }

    #[test]
    fn noise_gate_closes_quiet_signal_and_opens_for_loud_signal() {
        let mut cfg = NodeDspConfig {
            enabled: true,
            ..Default::default()
        };
        cfg.gate.enabled = true;
        cfg.gate.threshold_db = -30.0;
        cfg.gate.hold_ms = 0.0;
        cfg.gate.release_ms = 20.0;
        cfg.gate.range_db = -30.0;

        let mut proc = NodeDspProcessor::new(cfg, SR);
        let mut quiet = sine_stereo(1000.0, 0.005, 9600); // ~-46 dBFS
        let quiet_in = rms_db(&quiet, 6000);
        proc.process_interleaved(&mut quiet, 2);
        let quiet_out = rms_db(&quiet, 6000);
        assert!(
            quiet_in - quiet_out > 24.0,
            "expected gate attenuation >24dB, got {}dB",
            quiet_in - quiet_out
        );

        let mut loud = sine_stereo(1000.0, 0.5, 4800); // ~-6 dBFS
        let loud_in = rms_db(&loud, 2400);
        proc.process_interleaved(&mut loud, 2);
        let loud_out = rms_db(&loud, 2400);
        assert!(
            (loud_out - loud_in).abs() < 0.5,
            "expected gate open on loud signal, delta={}",
            loud_out - loud_in
        );
    }

    #[test]
    fn compressor_and_soft_limiter_bound_hot_signal() {
        let mut cfg = NodeDspConfig {
            enabled: true,
            ..Default::default()
        };
        cfg.compressor.enabled = true;
        cfg.compressor.threshold_db = -24.0;
        cfg.compressor.ratio = 4.0;
        cfg.compressor.knee_db = 0.0;
        cfg.compressor.attack_ms = 1.0;
        cfg.compressor.release_ms = 50.0;
        cfg.compressor.makeup_db = 0.0;
        cfg.compressor.limiter_enabled = false;

        let mut proc = NodeDspProcessor::new(cfg.clone(), SR);
        let mut hot = sine_stereo(1000.0, 0.5, 9600); // peak -6 dBFS
        let hot_in = rms_db(&hot, 4800);
        proc.process_interleaved(&mut hot, 2);
        let gr = hot_in - rms_db(&hot, 4800);
        assert!(gr > 8.0 && gr < 16.0, "expected ~13dB GR, got {gr}dB");

        // Soft limiter check (+12 dB sine stays strictly below -0.5 dBFS ceiling)
        cfg.compressor.ratio = 1.0;
        cfg.compressor.makeup_db = 0.0;
        cfg.compressor.limiter_enabled = true;
        cfg.compressor.limiter_ceiling_db = -0.5;
        proc.update_config(cfg);
        let ceiling = db_to_lin_f64(-0.5) as f32;
        let mut clipped = sine_stereo(1000.0, 4.0, 960);
        proc.process_interleaved(&mut clipped, 2);
        let max_peak = clipped.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(
            max_peak <= ceiling && max_peak > ceiling * 0.85,
            "peak={max_peak} ceiling={ceiling}"
        );
    }

    #[test]
    fn rnnoise_processes_480_frame_blocks_and_respects_dry_strength() {
        let mut cfg = NodeDspConfig {
            enabled: true,
            ..Default::default()
        };
        cfg.denoise.enabled = true;
        cfg.denoise.strength = 0.0;

        let mut proc = NodeDspProcessor::new(cfg.clone(), SR);
        let input = sine_stereo(440.0, 0.2, 480);
        let mut dry_out = input.clone();
        proc.process_interleaved(&mut dry_out, 2);
        for (&a, &b) in input.iter().zip(dry_out.iter()) {
            assert!((a - b).abs() < 1.0e-6);
        }

        cfg.denoise.strength = 1.0;
        proc.update_config(cfg);
        let mut wet_out = input;
        proc.process_interleaved(&mut wet_out, 2);
        assert!(wet_out.iter().all(|s| s.is_finite()));
        let energy: f32 = wet_out.iter().map(|s| s * s).sum();
        assert!(energy.is_finite());
    }

    #[test]
    fn probe_captures_bypass_gate_and_compressor_telemetry() {
        use crate::dsp_probe::{DspProbeChannel, DspProbeTarget};
        use crate::DspNodeTarget;

        let channel = DspProbeChannel::new();
        channel.set_target(Some(DspProbeTarget {
            target: DspNodeTarget::Source,
            node_id: "mic".into(),
        }));
        channel.set_mixer_running(true);
        channel.set_target_matched(true);
        let mut producer = channel.take_producer().unwrap();

        // 1) 旁路节点依然推送输入电平与 frame，且 GR=0、limiter=false、gate_open=true。
        let mut bypassed = NodeDspProcessor::new(NodeDspConfig::default(), SR);
        let mut buf = sine_stereo(1000.0, 0.25, 480);
        bypassed.process_interleaved_with_probe(&mut buf, 2, &mut producer);
        let snap = channel.poll();
        assert_eq!(snap.frames.len(), 1);
        let f0 = snap.frames[0];
        assert!(f0.gate_open);
        assert_eq!(f0.comp_gr_db, 0.0);
        assert!(!f0.limiter_active);
        assert!((f0.comp_in_db - f0.comp_out_db).abs() < 1.0e-5);
        assert!(f0.pre_denoise_peak > 0.2);

        // 2) 噪声门关闭场景
        let mut cfg = NodeDspConfig {
            enabled: true,
            ..Default::default()
        };
        cfg.gate.enabled = true;
        cfg.gate.threshold_db = -24.0;
        cfg.gate.hold_ms = 0.0;
        cfg.gate.release_ms = 15.0;
        cfg.gate.range_db = -36.0;
        let mut gated = NodeDspProcessor::new(cfg, SR);
        for _ in 0..8 {
            let mut quiet = sine_stereo(1000.0, 0.004, 480);
            gated.process_interleaved_with_probe(&mut quiet, 2, &mut producer);
        }
        let gate_snap = channel.poll();
        let last_gate = gate_snap.frames.last().unwrap();
        assert!(!last_gate.gate_open);
        assert!(last_gate.gate_gain_db < -12.0);
        assert!(last_gate.post_denoise_peak < last_gate.pre_denoise_peak);

        // 3) 压缩 GR + 软限幅激活标记
        let mut comp_cfg = NodeDspConfig {
            enabled: true,
            ..Default::default()
        };
        comp_cfg.compressor.enabled = true;
        comp_cfg.compressor.threshold_db = -24.0;
        comp_cfg.compressor.ratio = 4.0;
        comp_cfg.compressor.knee_db = 0.0;
        comp_cfg.compressor.attack_ms = 1.0;
        comp_cfg.compressor.release_ms = 80.0;
        comp_cfg.compressor.makeup_db = 12.0;
        comp_cfg.compressor.limiter_enabled = true;
        comp_cfg.compressor.limiter_ceiling_db = -0.5;
        let mut comp = NodeDspProcessor::new(comp_cfg, SR);
        let mut hot = sine_stereo(1000.0, 0.8, 480);
        comp.process_interleaved_with_probe(&mut hot, 2, &mut producer);
        let comp_snap = channel.poll();
        let last_comp = comp_snap.frames.last().unwrap();
        assert!(last_comp.comp_gr_db < -5.0, "gr={}", last_comp.comp_gr_db);
        assert!(last_comp.limiter_active);

        channel.return_producer(producer);
    }
}
