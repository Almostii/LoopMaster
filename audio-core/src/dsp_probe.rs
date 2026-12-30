//! 节点 DSP 实时无锁遥测探针与纯 Rust FFT 频谱分析。
//!
//! 实时边界：
//! - 弹窗关闭时，`mixer_worker` 仅执行一次 `AtomicBool` 读取（零锁、零拷贝、零分配、零 FFT）；
//! - 弹窗打开时，仅对当前查看的单个节点经预分配 `rtrb` SPSC 环写入单声道样本与 10 ms 块标量帧；
//! - 2048 点基-2 Cooley-Tukey FFT 仅在非实时轮询端（`poll_dsp_telemetry`）按需计算。

use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use rtrb::{Consumer, Producer, RingBuffer};
use serde::{Deserialize, Serialize};

use crate::{DspNodeTarget, INTERNAL_SAMPLE_RATE};

/// 频谱输出对数频段数量（20 Hz .. 20 kHz）。
pub const DSP_PROBE_SPECTRUM_BINS: usize = 64;

/// 实时频谱 FFT 点数（2 的幂次；48 kHz 下约 42.7 ms 窗长，兼顾低频分辨率与响应速度）。
pub const DSP_PROBE_FFT_SIZE: usize = 2048;

const RING_SAMPLE_CAPACITY: usize = 8192;
const RING_FRAME_CAPACITY: usize = 64;
const MAX_FRAMES_PER_POLL: usize = 16;
const FLOOR_DB: f32 = -80.0;
const MIN_FREQ_HZ: f32 = 20.0;
const MAX_FREQ_HZ: f32 = 20_000.0;
const SPEC_ATTACK: f32 = 0.65;
const SPEC_RELEASE: f32 = 0.28;

/// 单个 10 ms 混音块产生的 DSP 标量遥测帧（驱动降噪波形与压缩工作点/GR 时序）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DspProbeFrame {
    pub pre_denoise_peak: f32,
    pub post_denoise_peak: f32,
    pub pre_denoise_rms: f32,
    pub post_denoise_rms: f32,
    /// RNNoise VAD 人声概率（未启用时为 -1.0；启用时为 0.0..=1.0）。
    pub vad_prob: f32,
    pub gate_open: bool,
    /// 噪声门当前衰减量（-80.0..=0.0 dB）。
    pub gate_gain_db: f32,
    /// 压缩器输入峰值（-80.0..=12.0 dBFS）。
    pub comp_in_db: f32,
    /// 压缩/限幅器输出峰值（-80.0..=12.0 dBFS）。
    pub comp_out_db: f32,
    /// 本块最深增益衰减（-40.0..=0.0 dB，<= 0）。
    pub comp_gr_db: f32,
    /// 本块是否触发防爆音软限幅拐点。
    pub limiter_active: bool,
}

/// 遥测探针锁定的单个节点目标。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DspProbeTarget {
    pub target: DspNodeTarget,
    pub node_id: String,
}

/// 已绑定到 `MixerPlan` 具体数组索引的探针槽位。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DspProbeSlot {
    Source(usize),
    Bus(usize),
    Sink(usize),
}

/// 轮询返回给前端的遥测快照（频谱 + 自上次轮询以来新产生的标量帧）。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DspTelemetrySnapshot {
    pub active: bool,
    pub spectrum_pre_db: Vec<f32>,
    pub spectrum_post_db: Vec<f32>,
    pub frames: Vec<DspProbeFrame>,
}

/// 实时线程独占的无锁 SPSC 探针写入端。
pub struct DspProbeProducer {
    pre_samples: Producer<f32>,
    post_samples: Producer<f32>,
    frames: Producer<DspProbeFrame>,
}

impl DspProbeProducer {
    /// 写入处理前单声道样本（队列满时直接丢弃剩余，绝不阻塞实时线程）。
    pub fn push_mono_pre(&mut self, samples: &[f32], channels: usize) {
        push_mono(&mut self.pre_samples, samples, channels);
    }

    /// 写入处理后单声道样本（EQ 之后、压缩补偿之前）。
    pub fn push_mono_post(&mut self, samples: &[f32], channels: usize) {
        push_mono(&mut self.post_samples, samples, channels);
    }

    /// 写入本块标量遥测帧（队列满时丢弃，绝不阻塞）。
    pub fn push_frame(&mut self, frame: DspProbeFrame) {
        let _ = self.frames.push(frame);
    }
}

#[inline]
fn push_mono(ring: &mut Producer<f32>, samples: &[f32], channels: usize) {
    if channels == 0 || samples.is_empty() {
        return;
    }
    for frame in samples.chunks_exact(channels) {
        let mono = if channels >= 2 {
            0.5 * (frame[0] + frame[1])
        } else {
            frame[0]
        };
        let sanitized = if mono.is_finite() { mono } else { 0.0 };
        if ring.push(sanitized).is_err() {
            break;
        }
    }
}

/// 非实时轮询端消费者（内部复用循环窗、Hann 窗与 FFT 缓冲，无每帧大分配）。
pub struct DspProbeConsumer {
    pre_samples: Consumer<f32>,
    post_samples: Consumer<f32>,
    frames: Consumer<DspProbeFrame>,
    pre_window: [f32; DSP_PROBE_FFT_SIZE],
    post_window: [f32; DSP_PROBE_FFT_SIZE],
    pre_pos: usize,
    post_pos: usize,
    hann: [f32; DSP_PROBE_FFT_SIZE],
    smooth_pre_db: [f32; DSP_PROBE_SPECTRUM_BINS],
    smooth_post_db: [f32; DSP_PROBE_SPECTRUM_BINS],
    fft_re: [f32; DSP_PROBE_FFT_SIZE],
    fft_im: [f32; DSP_PROBE_FFT_SIZE],
    fft_mag: [f32; DSP_PROBE_FFT_SIZE / 2 + 1],
}

impl DspProbeConsumer {
    /// 清空队列、时域窗口和平滑频谱（切换目标节点或关闭探针时调用）。
    pub fn reset(&mut self) {
        while self.pre_samples.pop().is_ok() {}
        while self.post_samples.pop().is_ok() {}
        while self.frames.pop().is_ok() {}
        self.pre_window.fill(0.0);
        self.post_window.fill(0.0);
        self.pre_pos = 0;
        self.post_pos = 0;
        self.smooth_pre_db.fill(FLOOR_DB);
        self.smooth_post_db.fill(FLOOR_DB);
        self.fft_re.fill(0.0);
        self.fft_im.fill(0.0);
        self.fft_mag.fill(0.0);
    }

    /// 排空新样本/帧并按需计算 64 段对数频谱快照。
    pub fn poll(&mut self, active: bool) -> DspTelemetrySnapshot {
        while let Ok(s) = self.pre_samples.pop() {
            self.pre_window[self.pre_pos] = s;
            self.pre_pos = (self.pre_pos + 1) & (DSP_PROBE_FFT_SIZE - 1);
        }
        while let Ok(s) = self.post_samples.pop() {
            self.post_window[self.post_pos] = s;
            self.post_pos = (self.post_pos + 1) & (DSP_PROBE_FFT_SIZE - 1);
        }
        let mut frames = Vec::with_capacity(MAX_FRAMES_PER_POLL);
        while let Ok(frame) = self.frames.pop() {
            frames.push(frame);
        }
        if frames.len() > MAX_FRAMES_PER_POLL {
            let drain_count = frames.len() - MAX_FRAMES_PER_POLL;
            frames.drain(0..drain_count);
        }

        if !active {
            return DspTelemetrySnapshot::default();
        }

        compute_smoothed_spectrum(
            &self.pre_window,
            self.pre_pos,
            &self.hann,
            &mut self.fft_re,
            &mut self.fft_im,
            &mut self.fft_mag,
            &mut self.smooth_pre_db,
        );
        compute_smoothed_spectrum(
            &self.post_window,
            self.post_pos,
            &self.hann,
            &mut self.fft_re,
            &mut self.fft_im,
            &mut self.fft_mag,
            &mut self.smooth_post_db,
        );

        DspTelemetrySnapshot {
            active: true,
            spectrum_pre_db: self.smooth_pre_db.to_vec(),
            spectrum_post_db: self.smooth_post_db.to_vec(),
            frames,
        }
    }
}

fn build_hann_window() -> [f32; DSP_PROBE_FFT_SIZE] {
    let mut win = [0.0_f32; DSP_PROBE_FFT_SIZE];
    let denom = (DSP_PROBE_FFT_SIZE - 1) as f32;
    for (i, slot) in win.iter_mut().enumerate() {
        *slot = 0.5 * (1.0 - (2.0 * PI * (i as f32) / denom).cos());
    }
    win
}

/// 原地基-2 Cooley-Tukey 复数 FFT（要求 `re.len() == im.len()` 为 2 的幂次）。
fn fft_radix2_in_place(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    debug_assert_eq!(n, im.len());
    debug_assert!(n.is_power_of_two());

    // 位反转重排
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    // 蝶形迭代
    let mut len = 2usize;
    while len <= n {
        let half = len >> 1;
        let angle = -2.0 * PI / (len as f32);
        let wlen_re = angle.cos();
        let wlen_im = angle.sin();
        let mut start = 0usize;
        while start < n {
            let mut w_re = 1.0_f32;
            let mut w_im = 0.0_f32;
            for k in 0..half {
                let even = start + k;
                let odd = even + half;
                let t_re = w_re * re[odd] - w_im * im[odd];
                let t_im = w_re * im[odd] + w_im * re[odd];
                let u_re = re[even];
                let u_im = im[even];
                re[even] = u_re + t_re;
                im[even] = u_im + t_im;
                re[odd] = u_re - t_re;
                im[odd] = u_im - t_im;

                let next_w_re = w_re * wlen_re - w_im * wlen_im;
                w_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_w_re;
            }
            start += len;
        }
        len <<= 1;
    }
}

fn compute_smoothed_spectrum(
    window: &[f32; DSP_PROBE_FFT_SIZE],
    pos: usize,
    hann: &[f32; DSP_PROBE_FFT_SIZE],
    re: &mut [f32; DSP_PROBE_FFT_SIZE],
    im: &mut [f32; DSP_PROBE_FFT_SIZE],
    mag: &mut [f32; DSP_PROBE_FFT_SIZE / 2 + 1],
    smooth_db: &mut [f32; DSP_PROBE_SPECTRUM_BINS],
) {
    let mask = DSP_PROBE_FFT_SIZE - 1;
    for i in 0..DSP_PROBE_FFT_SIZE {
        let sample = window[(pos + i) & mask];
        re[i] = sample * hann[i];
        im[i] = 0.0;
    }

    fft_radix2_in_place(re, im);

    // Hann 窗相干增益 0.5 + 单边谱 ×2 → 4.0 / N，使满幅正弦波映射至 0 dBFS。
    let scale = 4.0 / (DSP_PROBE_FFT_SIZE as f32);
    let nyquist_bin = DSP_PROBE_FFT_SIZE / 2;
    for (k, slot) in mag.iter_mut().enumerate().take(nyquist_bin + 1) {
        let m = (re[k] * re[k] + im[k] * im[k]).sqrt() * scale;
        *slot = if k == 0 || k == nyquist_bin {
            m * 0.5
        } else {
            m
        };
    }

    let freq_ratio = MAX_FREQ_HZ / MIN_FREQ_HZ;
    let bin_hz = (INTERNAL_SAMPLE_RATE as f32) / (DSP_PROBE_FFT_SIZE as f32);
    let last_idx = (DSP_PROBE_SPECTRUM_BINS - 1) as f32;

    for (b, out_db) in smooth_db.iter_mut().enumerate() {
        let bf = b as f32;
        let f_c = MIN_FREQ_HZ * freq_ratio.powf(bf / last_idx);
        let f_lo = MIN_FREQ_HZ * freq_ratio.powf((bf - 0.5).max(0.0) / last_idx);
        let f_hi = MIN_FREQ_HZ * freq_ratio.powf((bf + 0.5).min(last_idx) / last_idx);

        let k_c = (f_c / bin_hz).clamp(0.0, nyquist_bin as f32);
        let k_lo = (f_lo / bin_hz).floor().clamp(0.0, nyquist_bin as f32) as usize;
        let k_hi = (f_hi / bin_hz).ceil().clamp(0.0, nyquist_bin as f32) as usize;

        let bin_mag = if k_hi <= k_lo {
            let lo = k_c.floor() as usize;
            let hi = (lo + 1).min(nyquist_bin);
            let frac = k_c - (lo as f32);
            mag[lo] * (1.0 - frac) + mag[hi] * frac
        } else {
            let mut peak = 0.0_f32;
            for &v in &mag[k_lo..=k_hi] {
                if v > peak {
                    peak = v;
                }
            }
            peak
        };

        let raw_db = (20.0 * bin_mag.max(1.0e-5).log10()).clamp(FLOOR_DB, 0.0);
        let coeff = if raw_db > *out_db {
            SPEC_ATTACK
        } else {
            SPEC_RELEASE
        };
        *out_db += (raw_db - *out_db) * coeff;
    }
}

/// 线程安全的共享遥测通道（不争抢 `AudioEngine` / `EngineService` 互斥锁）。
pub struct DspProbeChannel {
    active: AtomicBool,
    target_matched: AtomicBool,
    mixer_running: AtomicBool,
    target_gen: AtomicU64,
    target: Mutex<Option<DspProbeTarget>>,
    producer: Mutex<Option<DspProbeProducer>>,
    consumer: Mutex<DspProbeConsumer>,
}

impl Default for DspProbeChannel {
    fn default() -> Self {
        Self::new()
    }
}

impl DspProbeChannel {
    pub fn new() -> Self {
        let (pre_tx, pre_rx) = RingBuffer::<f32>::new(RING_SAMPLE_CAPACITY);
        let (post_tx, post_rx) = RingBuffer::<f32>::new(RING_SAMPLE_CAPACITY);
        let (frame_tx, frame_rx) = RingBuffer::<DspProbeFrame>::new(RING_FRAME_CAPACITY);
        Self {
            active: AtomicBool::new(false),
            target_matched: AtomicBool::new(false),
            mixer_running: AtomicBool::new(false),
            target_gen: AtomicU64::new(0),
            target: Mutex::new(None),
            producer: Mutex::new(Some(DspProbeProducer {
                pre_samples: pre_tx,
                post_samples: post_tx,
                frames: frame_tx,
            })),
            consumer: Mutex::new(DspProbeConsumer {
                pre_samples: pre_rx,
                post_samples: post_rx,
                frames: frame_rx,
                pre_window: [0.0; DSP_PROBE_FFT_SIZE],
                post_window: [0.0; DSP_PROBE_FFT_SIZE],
                pre_pos: 0,
                post_pos: 0,
                hann: build_hann_window(),
                smooth_pre_db: [FLOOR_DB; DSP_PROBE_SPECTRUM_BINS],
                smooth_post_db: [FLOOR_DB; DSP_PROBE_SPECTRUM_BINS],
                fft_re: [0.0; DSP_PROBE_FFT_SIZE],
                fft_im: [0.0; DSP_PROBE_FFT_SIZE],
                fft_mag: [0.0; DSP_PROBE_FFT_SIZE / 2 + 1],
            }),
        }
    }

    /// 设置或清除当前遥测目标节点（`None` 时实时热路径仅做一次 `AtomicBool` 读）。
    pub fn set_target(&self, next: Option<DspProbeTarget>) {
        let is_some = next.is_some();
        *self.target.lock().unwrap_or_else(|p| p.into_inner()) = next;
        self.target_matched.store(false, Ordering::Release);
        self.active.store(is_some, Ordering::Release);
        self.target_gen.fetch_add(1, Ordering::Release);
        self.consumer
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .reset();
    }

    pub fn current_target(&self) -> (u64, Option<DspProbeTarget>) {
        let gen = self.target_gen.load(Ordering::Acquire);
        let target = self
            .target
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        (gen, target)
    }

    #[inline]
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    #[inline]
    pub fn generation(&self) -> u64 {
        self.target_gen.load(Ordering::Acquire)
    }

    pub fn set_mixer_running(&self, running: bool) {
        self.mixer_running.store(running, Ordering::Release);
    }

    pub fn set_target_matched(&self, matched: bool) {
        self.target_matched.store(matched, Ordering::Release);
    }

    pub fn take_producer(&self) -> Option<DspProbeProducer> {
        self.producer
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
    }

    pub fn return_producer(&self, producer: DspProbeProducer) {
        *self.producer.lock().unwrap_or_else(|p| p.into_inner()) = Some(producer);
    }

    /// 轮询最新遥测快照（仅在 `active && mixer_running && target_matched` 时执行 FFT）。
    pub fn poll(&self) -> DspTelemetrySnapshot {
        let active = self.active.load(Ordering::Acquire)
            && self.mixer_running.load(Ordering::Acquire)
            && self.target_matched.load(Ordering::Acquire);
        self.consumer
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .poll(active)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_sine_blocks(producer: &mut DspProbeProducer, freq_hz: f32, amp: f32, blocks: usize) {
        let frames_per_block = 480usize;
        let sr = INTERNAL_SAMPLE_RATE as f32;
        let mut block = vec![0.0_f32; frames_per_block * 2];
        let mut n = 0usize;
        for _ in 0..blocks {
            for f in 0..frames_per_block {
                let s = (2.0 * PI * freq_hz * (n as f32) / sr).sin() * amp;
                block[f * 2] = s;
                block[f * 2 + 1] = s;
                n += 1;
            }
            producer.push_mono_pre(&block, 2);
            producer.push_mono_post(&block, 2);
        }
    }

    fn freq_to_bin(freq_hz: f32) -> usize {
        let ratio = (freq_hz / MIN_FREQ_HZ).log(MAX_FREQ_HZ / MIN_FREQ_HZ);
        (ratio * ((DSP_PROBE_SPECTRUM_BINS - 1) as f32))
            .round()
            .clamp(0.0, (DSP_PROBE_SPECTRUM_BINS - 1) as f32) as usize
    }

    #[test]
    fn fft_reports_expected_dbfs_peak_for_1khz_sine() {
        let channel = DspProbeChannel::new();
        channel.set_target(Some(DspProbeTarget {
            target: DspNodeTarget::Source,
            node_id: "src-1".into(),
        }));
        channel.set_mixer_running(true);
        channel.set_target_matched(true);

        let mut producer = channel.take_producer().expect("probe producer available");
        push_sine_blocks(&mut producer, 1000.0, 0.5, 6);

        // 连续轮询几次让时间平滑收敛到稳态
        let mut snap = channel.poll();
        for _ in 0..8 {
            snap = channel.poll();
        }
        assert!(snap.active);
        assert_eq!(snap.spectrum_pre_db.len(), DSP_PROBE_SPECTRUM_BINS);
        assert_eq!(snap.spectrum_post_db.len(), DSP_PROBE_SPECTRUM_BINS);

        let bin_1k = freq_to_bin(1000.0);
        let peak_1k = snap.spectrum_pre_db[(bin_1k - 1)..=(bin_1k + 1)]
            .iter()
            .copied()
            .fold(FLOOR_DB, f32::max);
        assert!(
            (-7.5..=-4.8).contains(&peak_1k),
            "expected 1kHz peak near -6dBFS, got {peak_1k}"
        );

        let bin_100 = freq_to_bin(100.0);
        let bin_10k = freq_to_bin(10_000.0);
        assert!(
            snap.spectrum_pre_db[bin_100] < -45.0,
            "100Hz leakage too high: {}",
            snap.spectrum_pre_db[bin_100]
        );
        assert!(
            snap.spectrum_pre_db[bin_10k] < -45.0,
            "10kHz leakage too high: {}",
            snap.spectrum_pre_db[bin_10k]
        );

        channel.return_producer(producer);
    }

    #[test]
    fn clearing_target_disables_probe_and_returns_inactive_snapshot() {
        let channel = DspProbeChannel::new();
        channel.set_target(Some(DspProbeTarget {
            target: DspNodeTarget::Bus,
            node_id: "bus-1".into(),
        }));
        channel.set_mixer_running(true);
        channel.set_target_matched(true);
        assert!(channel.is_active());

        channel.set_target(None);
        assert!(!channel.is_active());
        let snap = channel.poll();
        assert!(!snap.active);
        assert!(snap.spectrum_pre_db.is_empty());
        assert!(snap.frames.is_empty());
    }
}
