//! 节点原生轻量 DSP 配置模型（可序列化、可校验、随多场景预设独立保存）。
//!
//! 所有参数结构体均实现 `Default` 并标注 `#[serde(default)]`，保证旧版配置无损加载。
//! 仅启用 0 ms 模块（HPF / 噪声门 / 5 段参数 EQ / 压缩与软限幅）时严格零额外算法延迟；
//! 可选 RNNoise 语音降噪固定增加 10 ms（480 帧 @ 48 kHz）算法延迟，默认关闭。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::RouteGraphError;

/// 参数 EQ 固定频段数。
pub const DSP_EQ_BAND_COUNT: usize = 5;

/// DSP 挂载目标节点类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DspNodeTarget {
    Source,
    Bus,
    Sink,
}

/// 单个 EQ 频段的滤波器类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EqBandKind {
    LowShelf,
    Peak,
    HighShelf,
}

/// 高通滤波器（低切）配置（0 ms 新增延迟）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HpfConfig {
    pub enabled: bool,
    /// 截止频率（20.0..=300.0 Hz）。
    pub freq_hz: f32,
    /// 斜率（仅支持 12 或 24 dB/oct）。
    pub slope_db: u8,
}

impl Default for HpfConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            freq_hz: 80.0,
            slope_db: 24,
        }
    }
}

/// 可选 AI 语音降噪配置（RNNoise，固定 +10 ms 算法延迟，默认关闭）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DenoiseConfig {
    pub enabled: bool,
    /// 干湿比强度（0.0 = 纯干声，1.0 = 全降噪）。
    pub strength: f32,
}

impl Default for DenoiseConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            strength: 1.0,
        }
    }
}

/// 无前瞻噪声门配置（0 ms 新增延迟）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoiseGateConfig {
    pub enabled: bool,
    /// 开门阈值（-80.0..=0.0 dBFS）。
    pub threshold_db: f32,
    /// 开启时间（0.5..=100.0 ms）。
    pub attack_ms: f32,
    /// 保持时间（0.0..=500.0 ms）。
    pub hold_ms: f32,
    /// 释放时间（10.0..=1000.0 ms）。
    pub release_ms: f32,
    /// 关门衰减深度（-80.0..=0.0 dB）。
    pub range_db: f32,
}

impl Default for NoiseGateConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_db: -42.0,
            attack_ms: 3.0,
            hold_ms: 60.0,
            release_ms: 150.0,
            range_db: -36.0,
        }
    }
}

/// 参数 EQ 单段配置。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqBandConfig {
    pub enabled: bool,
    pub kind: EqBandKind,
    /// 中心/架式转折频率（20.0..=20000.0 Hz）。
    pub freq_hz: f32,
    /// 增益（-18.0..=18.0 dB）。
    pub gain_db: f32,
    /// 品质因数 Q（0.2..=12.0）。
    pub q: f32,
}

impl Default for EqBandConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            kind: EqBandKind::Peak,
            freq_hz: 1000.0,
            gain_db: 0.0,
            q: 1.0,
        }
    }
}

fn default_eq_bands() -> [EqBandConfig; DSP_EQ_BAND_COUNT] {
    [
        EqBandConfig {
            enabled: true,
            kind: EqBandKind::LowShelf,
            freq_hz: 80.0,
            gain_db: 0.0,
            q: 0.707,
        },
        EqBandConfig {
            enabled: true,
            kind: EqBandKind::Peak,
            freq_hz: 250.0,
            gain_db: 0.0,
            q: 1.0,
        },
        EqBandConfig {
            enabled: true,
            kind: EqBandKind::Peak,
            freq_hz: 1000.0,
            gain_db: 0.0,
            q: 1.0,
        },
        EqBandConfig {
            enabled: true,
            kind: EqBandKind::Peak,
            freq_hz: 4000.0,
            gain_db: 0.0,
            q: 1.0,
        },
        EqBandConfig {
            enabled: true,
            kind: EqBandKind::HighShelf,
            freq_hz: 10000.0,
            gain_db: 0.0,
            q: 0.707,
        },
    ]
}

/// 5 段参数 EQ 配置（0 ms 新增延迟）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqConfig {
    pub enabled: bool,
    pub bands: [EqBandConfig; DSP_EQ_BAND_COUNT],
}

impl Default for EqConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bands: default_eq_bands(),
        }
    }
}

/// 压缩器与无前瞻软限幅配置（0 ms 新增延迟）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompressorConfig {
    pub enabled: bool,
    /// 压缩阈值（-60.0..=0.0 dBFS）。
    pub threshold_db: f32,
    /// 压缩比（1.0..=20.0）。
    pub ratio: f32,
    /// 启动时间（0.5..=200.0 ms）。
    pub attack_ms: f32,
    /// 释放时间（10.0..=1000.0 ms）。
    pub release_ms: f32,
    /// 补偿增益（-12.0..=24.0 dB）。
    pub makeup_db: f32,
    /// 软拐点宽度（0.0..=24.0 dB）。
    pub knee_db: f32,
    /// 是否启用末端防爆音软限幅（0 ms `tanh` 拐点）。
    pub limiter_enabled: bool,
    /// 软限幅上限（-6.0..=0.0 dBFS）。
    pub limiter_ceiling_db: f32,
}

impl Default for CompressorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_db: -18.0,
            ratio: 3.0,
            attack_ms: 8.0,
            release_ms: 120.0,
            makeup_db: 0.0,
            knee_db: 6.0,
            limiter_enabled: true,
            limiter_ceiling_db: -0.5,
        }
    }
}

/// 单个节点（Source / Bus / Sink）的完整 DSP 效果链配置。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NodeDspConfig {
    /// 节点 DSP 总开关（关闭时 A/B 旁路，严格 0 拷贝 0 延迟）。
    pub enabled: bool,
    pub hpf: HpfConfig,
    pub denoise: DenoiseConfig,
    pub gate: NoiseGateConfig,
    pub eq: EqConfig,
    pub compressor: CompressorConfig,
}

impl NodeDspConfig {
    /// 是否与出厂默认状态完全一致（一致时可从配置 map 省略，保持 JSON 精简）。
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// 是否有至少一个生效中的 DSP 阶段。
    pub fn has_active_stage(&self) -> bool {
        self.enabled
            && (self.hpf.enabled
                || self.denoise.enabled
                || self.gate.enabled
                || self.eq.enabled
                || self.compressor.enabled)
    }

    /// 本节点 DSP 带来的额外算法延迟（ms）：仅 RNNoise 开启时为 10 ms。
    pub fn added_latency_ms(&self) -> u32 {
        if self.enabled && self.denoise.enabled {
            10
        } else {
            0
        }
    }

    /// 校验所有参数为有限数且处于合法范围。
    pub fn validate(&self) -> Result<(), RouteGraphError> {
        check_range("hpf.freq_hz", self.hpf.freq_hz, 20.0, 300.0)?;
        if self.hpf.slope_db != 12 && self.hpf.slope_db != 24 {
            return Err(RouteGraphError::InvalidDsp(format!(
                "hpf.slope_db 必须为 12 或 24，实际为 {}",
                self.hpf.slope_db
            )));
        }

        check_range("denoise.strength", self.denoise.strength, 0.0, 1.0)?;

        check_range("gate.threshold_db", self.gate.threshold_db, -80.0, 0.0)?;
        check_range("gate.attack_ms", self.gate.attack_ms, 0.5, 100.0)?;
        check_range("gate.hold_ms", self.gate.hold_ms, 0.0, 500.0)?;
        check_range("gate.release_ms", self.gate.release_ms, 10.0, 1000.0)?;
        check_range("gate.range_db", self.gate.range_db, -80.0, 0.0)?;

        for (index, band) in self.eq.bands.iter().enumerate() {
            check_range(
                &format!("eq.bands[{index}].freq_hz"),
                band.freq_hz,
                20.0,
                20_000.0,
            )?;
            check_range(
                &format!("eq.bands[{index}].gain_db"),
                band.gain_db,
                -18.0,
                18.0,
            )?;
            check_range(&format!("eq.bands[{index}].q"), band.q, 0.2, 12.0)?;
        }

        check_range(
            "compressor.threshold_db",
            self.compressor.threshold_db,
            -60.0,
            0.0,
        )?;
        check_range("compressor.ratio", self.compressor.ratio, 1.0, 20.0)?;
        check_range(
            "compressor.attack_ms",
            self.compressor.attack_ms,
            0.5,
            200.0,
        )?;
        check_range(
            "compressor.release_ms",
            self.compressor.release_ms,
            10.0,
            1000.0,
        )?;
        check_range(
            "compressor.makeup_db",
            self.compressor.makeup_db,
            -12.0,
            24.0,
        )?;
        check_range("compressor.knee_db", self.compressor.knee_db, 0.0, 24.0)?;
        check_range(
            "compressor.limiter_ceiling_db",
            self.compressor.limiter_ceiling_db,
            -6.0,
            0.0,
        )?;
        Ok(())
    }
}

fn check_range(name: &str, value: f32, min: f32, max: f32) -> Result<(), RouteGraphError> {
    if !value.is_finite() || value < min || value > max {
        return Err(RouteGraphError::InvalidDsp(format!(
            "{name} 超出范围 [{min}, {max}]，实际为 {value}"
        )));
    }
    Ok(())
}

/// 路由图级 DSP 配置映射（使用 `BTreeMap` 保持 JSON 键序稳定）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RouteDspConfig {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub sources: BTreeMap<String, NodeDspConfig>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub buses: BTreeMap<String, NodeDspConfig>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub sinks: BTreeMap<String, NodeDspConfig>,
}

impl RouteDspConfig {
    pub fn is_empty(&self) -> bool {
        self.sources.is_empty() && self.buses.is_empty() && self.sinks.is_empty()
    }

    pub fn get(&self, target: DspNodeTarget, node_id: &str) -> Option<&NodeDspConfig> {
        self.map_ref(target).get(node_id)
    }

    /// 设置节点 DSP 配置；若等于默认配置则移除条目保持配置整洁。
    pub fn set(&mut self, target: DspNodeTarget, node_id: &str, config: NodeDspConfig) {
        let map = self.map_mut(target);
        if config.is_default() {
            map.remove(node_id);
        } else {
            map.insert(node_id.to_owned(), config);
        }
    }

    pub fn remove(&mut self, target: DspNodeTarget, node_id: &str) {
        self.map_mut(target).remove(node_id);
    }

    /// 当节点 ID 迁移（如 ProcessLoopback 切换为硬件设备）时同步迁移 DSP 配置。
    pub fn rename_key(&mut self, target: DspNodeTarget, old_id: &str, new_id: &str) {
        let map = self.map_mut(target);
        if let Some(cfg) = map.remove(old_id) {
            map.insert(new_id.to_owned(), cfg);
        }
    }

    fn map_ref(&self, target: DspNodeTarget) -> &BTreeMap<String, NodeDspConfig> {
        match target {
            DspNodeTarget::Source => &self.sources,
            DspNodeTarget::Bus => &self.buses,
            DspNodeTarget::Sink => &self.sinks,
        }
    }

    fn map_mut(&mut self, target: DspNodeTarget) -> &mut BTreeMap<String, NodeDspConfig> {
        match target {
            DspNodeTarget::Source => &mut self.sources,
            DspNodeTarget::Bus => &mut self.buses,
            DspNodeTarget::Sink => &mut self.sinks,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_valid_and_reports_zero_latency() {
        let cfg = NodeDspConfig::default();
        assert!(cfg.is_default());
        assert!(!cfg.has_active_stage());
        assert_eq!(cfg.added_latency_ms(), 0);
        cfg.validate().unwrap();
    }

    #[test]
    fn latency_reports_10ms_only_when_master_and_denoise_enabled() {
        let mut cfg = NodeDspConfig::default();
        cfg.denoise.enabled = true;
        assert_eq!(cfg.added_latency_ms(), 0);
        assert!(!cfg.has_active_stage());

        cfg.enabled = true;
        assert_eq!(cfg.added_latency_ms(), 10);
        assert!(cfg.has_active_stage());
    }

    #[test]
    fn validate_rejects_nan_and_out_of_range_values() {
        let mut cfg = NodeDspConfig::default();
        cfg.hpf.freq_hz = f32::NAN;
        assert!(matches!(
            cfg.validate().unwrap_err(),
            RouteGraphError::InvalidDsp(_)
        ));

        let mut cfg = NodeDspConfig::default();
        cfg.hpf.slope_db = 18;
        assert!(matches!(
            cfg.validate().unwrap_err(),
            RouteGraphError::InvalidDsp(_)
        ));

        let mut cfg = NodeDspConfig::default();
        cfg.eq.bands[2].gain_db = 24.0;
        assert!(matches!(
            cfg.validate().unwrap_err(),
            RouteGraphError::InvalidDsp(_)
        ));

        let mut cfg = NodeDspConfig::default();
        cfg.eq.bands[0].q = 0.1;
        assert!(matches!(
            cfg.validate().unwrap_err(),
            RouteGraphError::InvalidDsp(_)
        ));

        let mut cfg = NodeDspConfig::default();
        cfg.compressor.ratio = 25.0;
        assert!(matches!(
            cfg.validate().unwrap_err(),
            RouteGraphError::InvalidDsp(_)
        ));
    }

    #[test]
    fn route_dsp_map_prunes_default_and_renames_keys() {
        let mut map = RouteDspConfig::default();
        let mut cfg = NodeDspConfig {
            enabled: true,
            ..Default::default()
        };
        cfg.hpf.enabled = true;

        map.set(DspNodeTarget::Source, "s1", cfg.clone());
        assert_eq!(map.get(DspNodeTarget::Source, "s1"), Some(&cfg));

        map.rename_key(DspNodeTarget::Source, "s1", "s2");
        assert!(map.get(DspNodeTarget::Source, "s1").is_none());
        assert_eq!(map.get(DspNodeTarget::Source, "s2"), Some(&cfg));

        map.set(DspNodeTarget::Source, "s2", NodeDspConfig::default());
        assert!(map.is_empty());
    }
}
