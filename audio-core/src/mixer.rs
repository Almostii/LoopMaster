//! 平台无关的固定 block 两阶段混音计划。
//!
//! [`MixerPlan`] 在非实时线程由 [`RouteGraph`] 编译得到。编译阶段完成 ID 查找、
//! 增益换算和通道边界校验；实时 [`MixerPlan::process`] 只使用调用方提供的切片与
//! 计划内预分配的 Bus 缓冲，不分配内存、不加锁、不等待。

use crate::{
    tap_bypassed_block, BusId, DspNodeTarget, DspProbeProducer, DspProbeSlot, DspProbeTarget,
    NodeDspProcessor, RouteGraph, RouteGraphError, SendId, SendSpec, SinkId, SourceId,
    INTERNAL_SAMPLE_RATE,
};
use thiserror::Error;

#[derive(Debug, Error, PartialEq)]
pub enum MixerError {
    #[error("block frame 数必须大于 0")]
    ZeroBlockFrames,
    #[error("输入 source 声道数必须大于 0")]
    ZeroSourceChannels,
    #[error("输出 sink 声道数必须大于 0")]
    ZeroSinkChannels,
    #[error("路由图错误: {0}")]
    Graph(#[from] RouteGraphError),
    #[error("send {send_index} 的 source channel {channel} 超出范围 {channels}")]
    SourceChannelOutOfRange {
        send_index: usize,
        channel: u16,
        channels: usize,
    },
    #[error("send {send_index} 的 bus channel {channel} 超出范围 {channels}")]
    BusChannelOutOfRange {
        send_index: usize,
        channel: u16,
        channels: usize,
    },
    #[error("send {send_index} 的 sink channel {channel} 超出范围 {channels}")]
    SinkChannelOutOfRange {
        send_index: usize,
        channel: u16,
        channels: usize,
    },
    #[error("source block 数量 {actual} 与计划要求 {expected} 不一致")]
    SourceCountMismatch { expected: usize, actual: usize },
    #[error("sink block 数量 {actual} 与计划要求 {expected} 不一致")]
    SinkCountMismatch { expected: usize, actual: usize },
    #[error("source {index} 样本长度 {actual}，期望不超过 {expected}")]
    SourceBlockLength {
        index: usize,
        expected: usize,
        actual: usize,
    },
    #[error("source {index} 样本长度 {samples} 不能按 {channels} 声道对齐")]
    SourceBlockUnaligned {
        index: usize,
        samples: usize,
        channels: usize,
    },
    #[error("sink {index} 样本长度 {actual}，期望 {expected}")]
    SinkBlockLength {
        index: usize,
        expected: usize,
        actual: usize,
    },
    #[error("block 样本容量溢出")]
    BlockSampleCountOverflow,
}

#[derive(Clone, Debug)]
struct CompiledSend {
    /// 该 send 的稳定标识，用于把逐通道峰值回传给调用方按 send 聚合。
    id: SendId,
    input_index: usize,
    output_index: usize,
    gain_linear: f32,
    muted: bool,
    enabled: bool,
    /// 空映射表示 identity 映射；非空切片保存 input -> output 映射。
    channel_map: Vec<(usize, usize)>,
}

/// 非实时构建、实时复用的固定 block 两阶段混音计划。
///
/// 图中的路由固定为 `source -> bus -> sink`：首先所有 Source send 累加到内部 Bus
/// block，再将每个 Bus send 混入 Sink block。Bus block 在创建计划时一次性分配，
/// `process` 不会执行堆分配。
#[derive(Clone, Debug)]
pub struct MixerPlan {
    block_frames: usize,
    source_channels: usize,
    bus_channels: usize,
    sink_channels: usize,
    source_count: usize,
    bus_count: usize,
    sink_count: usize,
    source_ids: Vec<SourceId>,
    bus_ids: Vec<BusId>,
    sink_ids: Vec<SinkId>,
    source_sends: Vec<CompiledSend>,
    bus_sends: Vec<CompiledSend>,
    source_dsp: Vec<NodeDspProcessor>,
    bus_dsp: Vec<NodeDspProcessor>,
    sink_dsp: Vec<NodeDspProcessor>,
    /// 预分配音源 DSP 临时缓冲（仅对启用 DSP 的 source 拷贝处理，避免原地改写调用方切片）。
    source_scratch: Vec<f32>,
    bus_blocks: Vec<f32>,
    /// 每条 send 在最近一次 `process` 后输出的逐通道（L/R）峰值幅度（0.0~1.0）。
    /// 顺序为 `source_sends` 全体后接 `bus_sends` 全体，与 `send_ids` 一一对应。
    send_peaks: Vec<(SendId, [f32; 2])>,
    /// 每条 send 在最近一次 `process` 后输出的逐通道（L/R）RMS 幅度（0.0~1.0）。
    /// 与 `send_peaks` 同序同批计算，供电平表的 RMS 读数（dBFS = 20·log10(rms)）。
    send_rms: Vec<(SendId, [f32; 2])>,
}

impl MixerPlan {
    /// 从路由图编译混音计划。
    ///
    /// `channel_map` 的每一项解释为 `(input_channel, output_channel)`。空映射表示
    /// 按相同声道序号连接，超出任一端声道数的部分不参与混音。Bus 的内部声道数
    /// 取 source/sink 声道数中的较大值，因此同一个计划可保持端点的完整通道信息。
    pub fn new(
        graph: &RouteGraph,
        block_frames: usize,
        source_channels: usize,
        sink_channels: usize,
    ) -> Result<Self, MixerError> {
        Self::new_preserving_dsp(graph, block_frames, source_channels, sink_channels, None)
    }

    /// 编译新的混音计划，并尽量迁移旧计划中同 ID 节点的 DSP 运行时状态，
    /// 确保运行中拖拽 EQ/门限/压缩参数时不断声、不爆音、不重新分配 RNNoise 状态机。
    pub fn new_preserving_dsp(
        graph: &RouteGraph,
        block_frames: usize,
        source_channels: usize,
        sink_channels: usize,
        mut previous: Option<&mut MixerPlan>,
    ) -> Result<Self, MixerError> {
        if block_frames == 0 {
            return Err(MixerError::ZeroBlockFrames);
        }
        if source_channels == 0 {
            return Err(MixerError::ZeroSourceChannels);
        }
        if sink_channels == 0 {
            return Err(MixerError::ZeroSinkChannels);
        }

        let bus_channels = source_channels.max(sink_channels);
        let source_block_samples = block_frames
            .checked_mul(source_channels)
            .ok_or(MixerError::BlockSampleCountOverflow)?;
        let bus_block_samples = block_frames
            .checked_mul(bus_channels)
            .ok_or(MixerError::BlockSampleCountOverflow)?;
        block_frames
            .checked_mul(sink_channels)
            .ok_or(MixerError::BlockSampleCountOverflow)?;
        let source_scratch_total = graph
            .sources
            .len()
            .checked_mul(source_block_samples)
            .ok_or(MixerError::BlockSampleCountOverflow)?;
        let bus_block_total = graph
            .buses
            .len()
            .checked_mul(bus_block_samples)
            .ok_or(MixerError::BlockSampleCountOverflow)?;
        graph.validate()?;

        let mut source_sends = Vec::new();
        let mut bus_sends = Vec::new();
        for (send_index, send) in graph.sends.iter().enumerate() {
            match send {
                SendSpec::SourceToBus {
                    source_id, bus_id, ..
                } => {
                    let source_index = graph
                        .sources
                        .iter()
                        .position(|source| source.id == *source_id)
                        .ok_or_else(|| {
                            MixerError::Graph(RouteGraphError::MissingSource(source_id.0.clone()))
                        })?;
                    let bus_index = graph
                        .buses
                        .iter()
                        .position(|bus| bus.id == *bus_id)
                        .ok_or_else(|| {
                            MixerError::Graph(RouteGraphError::MissingBus(bus_id.0.clone()))
                        })?;
                    let channel_map = compile_channel_map(
                        send.channel_map(),
                        send_index,
                        source_channels,
                        bus_channels,
                        ChannelSide::Source,
                        ChannelSide::Bus,
                    )?;
                    source_sends.push(CompiledSend {
                        id: send.id().clone(),
                        input_index: source_index,
                        output_index: bus_index,
                        gain_linear: db_to_linear(send.gain_db()),
                        muted: send.muted(),
                        enabled: send.enabled(),
                        channel_map,
                    });
                }
                SendSpec::BusToSink {
                    bus_id, sink_id, ..
                } => {
                    let bus_index = graph
                        .buses
                        .iter()
                        .position(|bus| bus.id == *bus_id)
                        .ok_or_else(|| {
                            MixerError::Graph(RouteGraphError::MissingBus(bus_id.0.clone()))
                        })?;
                    let sink_index = graph
                        .sinks
                        .iter()
                        .position(|sink| sink.id == *sink_id)
                        .ok_or_else(|| {
                            MixerError::Graph(RouteGraphError::MissingSink(sink_id.0.clone()))
                        })?;
                    let channel_map = compile_channel_map(
                        send.channel_map(),
                        send_index,
                        bus_channels,
                        sink_channels,
                        ChannelSide::Bus,
                        ChannelSide::Sink,
                    )?;
                    bus_sends.push(CompiledSend {
                        id: send.id().clone(),
                        input_index: bus_index,
                        output_index: sink_index,
                        gain_linear: db_to_linear(send.gain_db()),
                        muted: send.muted(),
                        enabled: send.enabled(),
                        channel_map,
                    });
                }
            }
        }

        // 每条 send 占一项，初始峰值为 0。顺序与 process 中统计顺序一致。
        let mut send_peaks = Vec::with_capacity(source_sends.len() + bus_sends.len());
        let mut send_rms = Vec::with_capacity(source_sends.len() + bus_sends.len());
        for send in source_sends.iter().chain(bus_sends.iter()) {
            send_peaks.push((send.id.clone(), [0.0f32; 2]));
            send_rms.push((send.id.clone(), [0.0f32; 2]));
        }

        let sr = INTERNAL_SAMPLE_RATE as f64;
        let source_ids: Vec<SourceId> = graph.sources.iter().map(|s| s.id.clone()).collect();
        let bus_ids: Vec<BusId> = graph.buses.iter().map(|b| b.id.clone()).collect();
        let sink_ids: Vec<SinkId> = graph.sinks.iter().map(|s| s.id.clone()).collect();

        let source_dsp = graph
            .sources
            .iter()
            .map(|s| {
                let cfg = graph
                    .dsp
                    .get(DspNodeTarget::Source, &s.id.0)
                    .cloned()
                    .unwrap_or_default();
                if let Some(prev) = previous.as_deref_mut() {
                    if let Some(idx) = prev.source_ids.iter().position(|id| id == &s.id) {
                        let mut proc = std::mem::replace(
                            &mut prev.source_dsp[idx],
                            NodeDspProcessor::new(Default::default(), sr),
                        );
                        proc.update_config(cfg);
                        return proc;
                    }
                }
                NodeDspProcessor::new(cfg, sr)
            })
            .collect();
        let bus_dsp = graph
            .buses
            .iter()
            .map(|b| {
                let cfg = graph
                    .dsp
                    .get(DspNodeTarget::Bus, &b.id.0)
                    .cloned()
                    .unwrap_or_default();
                if let Some(prev) = previous.as_deref_mut() {
                    if let Some(idx) = prev.bus_ids.iter().position(|id| id == &b.id) {
                        let mut proc = std::mem::replace(
                            &mut prev.bus_dsp[idx],
                            NodeDspProcessor::new(Default::default(), sr),
                        );
                        proc.update_config(cfg);
                        return proc;
                    }
                }
                NodeDspProcessor::new(cfg, sr)
            })
            .collect();
        let sink_dsp = graph
            .sinks
            .iter()
            .map(|s| {
                let cfg = graph
                    .dsp
                    .get(DspNodeTarget::Sink, &s.id.0)
                    .cloned()
                    .unwrap_or_default();
                if let Some(prev) = previous.as_deref_mut() {
                    if let Some(idx) = prev.sink_ids.iter().position(|id| id == &s.id) {
                        let mut proc = std::mem::replace(
                            &mut prev.sink_dsp[idx],
                            NodeDspProcessor::new(Default::default(), sr),
                        );
                        proc.update_config(cfg);
                        return proc;
                    }
                }
                NodeDspProcessor::new(cfg, sr)
            })
            .collect();

        Ok(Self {
            block_frames,
            source_channels,
            bus_channels,
            sink_channels,
            source_count: graph.sources.len(),
            bus_count: graph.buses.len(),
            sink_count: graph.sinks.len(),
            source_ids,
            bus_ids,
            sink_ids,
            source_sends,
            bus_sends,
            source_dsp,
            bus_dsp,
            sink_dsp,
            source_scratch: vec![0.0; source_scratch_total],
            bus_blocks: vec![0.0; bus_block_total],
            send_peaks,
            send_rms,
        })
    }

    pub const fn block_frames(&self) -> usize {
        self.block_frames
    }
    pub const fn source_channels(&self) -> usize {
        self.source_channels
    }
    pub const fn bus_channels(&self) -> usize {
        self.bus_channels
    }
    pub const fn sink_channels(&self) -> usize {
        self.sink_channels
    }
    pub const fn source_count(&self) -> usize {
        self.source_count
    }
    pub const fn bus_count(&self) -> usize {
        self.bus_count
    }
    pub const fn sink_count(&self) -> usize {
        self.sink_count
    }
    /// 最近一次 [`process`](Self::process) 后各条 send 的逐通道（L/R）输出峰值。
    ///
    /// 每个元素为 `(send_id, [left_peak, right_peak])`，峰值幅度 0.0~1.0。
    /// 顺序与内部 `source_sends` 接 `bus_sends` 一致，调用方据此按 send 聚合。
    pub fn send_peaks(&self) -> &[(SendId, [f32; 2])] {
        &self.send_peaks
    }

    /// 最近一次 [`process`](Self::process) 后各条 send 的逐通道（L/R）RMS 幅度。
    ///
    /// 每个元素为 `(send_id, [left_rms, right_rms])`，幅度 0.0~1.0。
    /// 顺序与 [`send_peaks`](Self::send_peaks) 一致；静音/禁用的 send 为 0。
    pub fn send_rms(&self) -> &[(SendId, [f32; 2])] {
        &self.send_rms
    }

    /// 最近一次 [`process`](Self::process) 后指定 bus 的混音结果只读视图。
    ///
    /// 返回交错 f32 切片，长度 = `block_frames() × bus_channels()`；
    /// `bus_index` 为 `graph.buses` 中的序号，越界返回 `None`。
    ///
    /// 语义说明：该缓冲是"各 source send 应用增益后的 bus 累加和"，
    /// **不含** bus→sink send 的增益/静音/enable（那在阶段 2 才应用）。
    /// 视图仅在下一次 `process` 调用前有效，调用方应立即拷贝。
    /// 实时安全：仅一次切片运算，无锁无分配。
    pub fn bus_block(&self, bus_index: usize) -> Option<&[f32]> {
        let bus_block_samples = self.block_frames * self.bus_channels;
        let start = bus_index.checked_mul(bus_block_samples)?;
        self.bus_blocks.get(start..start + bus_block_samples)
    }

    /// 解析遥测探针目标在当前混音计划中的数组索引槽位。
    pub fn resolve_probe_slot(&self, target: &DspProbeTarget) -> Option<DspProbeSlot> {
        match target.target {
            DspNodeTarget::Source => self
                .source_ids
                .iter()
                .position(|id| id.0 == target.node_id)
                .map(DspProbeSlot::Source),
            DspNodeTarget::Bus => self
                .bus_ids
                .iter()
                .position(|id| id.0 == target.node_id)
                .map(DspProbeSlot::Bus),
            DspNodeTarget::Sink => self
                .sink_ids
                .iter()
                .position(|id| id.0 == target.node_id)
                .map(DspProbeSlot::Sink),
        }
    }

    /// 将 source block 经内部 Bus 混音到 sink block。
    ///
    /// source 可短于固定 block 长度，缺少的尾帧按静音处理；sink 必须提供完整
    /// block。输出与内部 Bus block 均会先清零。该方法不做削波。
    pub fn process(
        &mut self,
        source_blocks: &[&[f32]],
        sink_blocks: &mut [&mut [f32]],
    ) -> Result<(), MixerError> {
        self.process_with_probe(source_blocks, sink_blocks, None)
    }

    /// 将 source block 经内部 Bus 混音到 sink block，并在命中 `probe` 槽位时记录单节点实时遥测。
    pub fn process_with_probe(
        &mut self,
        source_blocks: &[&[f32]],
        sink_blocks: &mut [&mut [f32]],
        mut probe: Option<(DspProbeSlot, &mut DspProbeProducer)>,
    ) -> Result<(), MixerError> {
        if source_blocks.len() != self.source_count {
            return Err(MixerError::SourceCountMismatch {
                expected: self.source_count,
                actual: source_blocks.len(),
            });
        }
        if sink_blocks.len() != self.sink_count {
            return Err(MixerError::SinkCountMismatch {
                expected: self.sink_count,
                actual: sink_blocks.len(),
            });
        }

        let source_block_samples = self.block_frames * self.source_channels;
        let sink_block_samples = self.block_frames * self.sink_channels;
        for (index, source) in source_blocks.iter().enumerate() {
            if source.len() > source_block_samples {
                return Err(MixerError::SourceBlockLength {
                    index,
                    expected: source_block_samples,
                    actual: source.len(),
                });
            }
            if !source.len().is_multiple_of(self.source_channels) {
                return Err(MixerError::SourceBlockUnaligned {
                    index,
                    samples: source.len(),
                    channels: self.source_channels,
                });
            }
        }
        for (index, sink) in sink_blocks.iter().enumerate() {
            if sink.len() != sink_block_samples {
                return Err(MixerError::SinkBlockLength {
                    index,
                    expected: sink_block_samples,
                    actual: sink.len(),
                });
            }
        }

        self.bus_blocks.fill(0.0);
        for sink in sink_blocks.iter_mut() {
            sink.fill(0.0);
        }

        // 1) 音源级 DSP：仅对开启 DSP 的音源拷贝至预分配 scratch 并原地处理；
        //    关闭 DSP 的音源直接零拷贝读取调用方切片（命中探针时只读采样）。
        for (index, dsp) in self.source_dsp.iter_mut().enumerate() {
            let probe_hit =
                matches!(probe.as_ref(), Some((DspProbeSlot::Source(i), _)) if *i == index);
            if !dsp.is_active() {
                if probe_hit {
                    if let Some((_, producer)) = probe.as_mut() {
                        tap_bypassed_block(source_blocks[index], self.source_channels, producer);
                    }
                }
                continue;
            }
            let offset = index * source_block_samples;
            let dst = &mut self.source_scratch[offset..offset + source_block_samples];
            let src = source_blocks[index];
            dst[..src.len()].copy_from_slice(src);
            if src.len() < source_block_samples {
                dst[src.len()..].fill(0.0);
            }
            if probe_hit {
                if let Some((_, producer)) = probe.as_mut() {
                    dsp.process_interleaved_with_probe(dst, self.source_channels, producer);
                }
            } else {
                dsp.process_interleaved(dst, self.source_channels);
            }
        }

        let bus_block_samples = self.block_frames * self.bus_channels;
        // 统计每条 send 的逐通道（L/R）峰值与 RMS，静音/禁用的 send 记为 0。
        // 顺序与 `send_peaks` 初始化一致：先 source_sends 后 bus_sends。
        let mut meter_index = 0;
        for send in &self.source_sends {
            if send.muted || !send.enabled {
                self.send_peaks[meter_index].1 = [0.0f32; 2];
                self.send_rms[meter_index].1 = [0.0f32; 2];
                meter_index += 1;
                continue;
            }
            let source = if self.source_dsp[send.input_index].is_active() {
                let offset = send.input_index * source_block_samples;
                &self.source_scratch[offset..offset + source_block_samples]
            } else {
                source_blocks[send.input_index]
            };
            let bus_offset = send.output_index * bus_block_samples;
            let bus = &mut self.bus_blocks[bus_offset..bus_offset + bus_block_samples];
            let (peaks, rms) =
                mix_block(source, self.source_channels, bus, self.bus_channels, send);
            self.send_peaks[meter_index].1 = peaks;
            self.send_rms[meter_index].1 = rms;
            meter_index += 1;
        }

        // 2) 输出通道（Bus）级 DSP：在 bus→sink 混音和监听抽头读取前原地生效，
        //    确保物理输出与无线监听均听到一致的总线处理结果。
        for (bus_index, dsp) in self.bus_dsp.iter_mut().enumerate() {
            let probe_hit =
                matches!(probe.as_ref(), Some((DspProbeSlot::Bus(i), _)) if *i == bus_index);
            let bus_offset = bus_index * bus_block_samples;
            let bus = &mut self.bus_blocks[bus_offset..bus_offset + bus_block_samples];
            if !dsp.is_active() {
                if probe_hit {
                    if let Some((_, producer)) = probe.as_mut() {
                        tap_bypassed_block(bus, self.bus_channels, producer);
                    }
                }
                continue;
            }
            if probe_hit {
                if let Some((_, producer)) = probe.as_mut() {
                    dsp.process_interleaved_with_probe(bus, self.bus_channels, producer);
                }
            } else {
                dsp.process_interleaved(bus, self.bus_channels);
            }
        }

        for send in &self.bus_sends {
            if send.muted || !send.enabled {
                self.send_peaks[meter_index].1 = [0.0f32; 2];
                self.send_rms[meter_index].1 = [0.0f32; 2];
                meter_index += 1;
                continue;
            }
            let bus_offset = send.input_index * bus_block_samples;
            let bus = &self.bus_blocks[bus_offset..bus_offset + bus_block_samples];
            let sink = &mut sink_blocks[send.output_index];
            let (peaks, rms) = mix_block(bus, self.bus_channels, sink, self.sink_channels, send);
            self.send_peaks[meter_index].1 = peaks;
            self.send_rms[meter_index].1 = rms;
            meter_index += 1;
        }

        // 3) 外部输出（Sink）级 DSP：原地作用于各独立输出缓冲，互不污染。
        for (sink_index, dsp) in self.sink_dsp.iter_mut().enumerate() {
            let probe_hit =
                matches!(probe.as_ref(), Some((DspProbeSlot::Sink(i), _)) if *i == sink_index);
            if !dsp.is_active() {
                if probe_hit {
                    if let Some((_, producer)) = probe.as_mut() {
                        tap_bypassed_block(sink_blocks[sink_index], self.sink_channels, producer);
                    }
                }
                continue;
            }
            if probe_hit {
                if let Some((_, producer)) = probe.as_mut() {
                    dsp.process_interleaved_with_probe(
                        sink_blocks[sink_index],
                        self.sink_channels,
                        producer,
                    );
                }
            } else {
                dsp.process_interleaved(sink_blocks[sink_index], self.sink_channels);
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum ChannelSide {
    Source,
    Bus,
    Sink,
}

fn compile_channel_map(
    map: &[(u16, u16)],
    send_index: usize,
    input_channels: usize,
    output_channels: usize,
    input_side: ChannelSide,
    output_side: ChannelSide,
) -> Result<Vec<(usize, usize)>, MixerError> {
    let mut compiled = Vec::with_capacity(map.len());
    for &(input_channel, output_channel) in map {
        if usize::from(input_channel) >= input_channels {
            return Err(channel_out_of_range(
                input_side,
                send_index,
                input_channel,
                input_channels,
            ));
        }
        if usize::from(output_channel) >= output_channels {
            return Err(channel_out_of_range(
                output_side,
                send_index,
                output_channel,
                output_channels,
            ));
        }
        compiled.push((usize::from(input_channel), usize::from(output_channel)));
    }
    Ok(compiled)
}

fn channel_out_of_range(
    side: ChannelSide,
    send_index: usize,
    channel: u16,
    channels: usize,
) -> MixerError {
    match side {
        ChannelSide::Source => MixerError::SourceChannelOutOfRange {
            send_index,
            channel,
            channels,
        },
        ChannelSide::Bus => MixerError::BusChannelOutOfRange {
            send_index,
            channel,
            channels,
        },
        ChannelSide::Sink => MixerError::SinkChannelOutOfRange {
            send_index,
            channel,
            channels,
        },
    }
}

/// 将单条 send 的 `input` 混入 `output`，返回该 send 在输出块上的逐通道
/// （L/R，即第 0/1 声道）峰值与 RMS 幅度（0.0~1.0）。
///
/// - 峰值取绝对值最大；
/// - RMS 取均方根（`sqrt(mean(sample²))`），按本块 `available_frames` 归一，
///   反映该 send 实际送入下游的电平，供逐通道电平表的 peak/RMS 读数使用。
///
/// 两者均在增益应用后统计，不分配内存。
fn mix_block(
    input: &[f32],
    input_channels: usize,
    output: &mut [f32],
    output_channels: usize,
    send: &CompiledSend,
) -> ([f32; 2], [f32; 2]) {
    let available_frames = input.len() / input_channels;
    let mut peaks = [0.0f32; 2];
    let mut sumsq = [0.0f64; 2];
    if send.channel_map.is_empty() {
        let mapped_channels = input_channels.min(output_channels);
        for frame in 0..available_frames {
            let input_base = frame * input_channels;
            let output_base = frame * output_channels;
            for channel in 0..mapped_channels {
                let sample = input[input_base + channel] * send.gain_linear;
                output[output_base + channel] += sample;
                let mag = sample.abs();
                if channel < 2 {
                    if mag > peaks[channel] {
                        peaks[channel] = mag;
                    }
                    let value = f64::from(sample);
                    sumsq[channel] += value * value;
                }
            }
        }
    } else {
        for frame in 0..available_frames {
            let input_base = frame * input_channels;
            let output_base = frame * output_channels;
            for &(input_channel, output_channel) in &send.channel_map {
                let sample = input[input_base + input_channel] * send.gain_linear;
                output[output_base + output_channel] += sample;
                if output_channel < 2 {
                    let mag = sample.abs();
                    if mag > peaks[output_channel] {
                        peaks[output_channel] = mag;
                    }
                    let value = f64::from(sample);
                    sumsq[output_channel] += value * value;
                }
            }
        }
    }
    let frame_count = available_frames.max(1);
    let rms = [
        (sumsq[0] / frame_count as f64).sqrt() as f32,
        (sumsq[1] / frame_count as f64).sqrt() as f32,
    ];
    (peaks, rms)
}

fn db_to_linear(gain_db: f32) -> f32 {
    10.0_f32.powf(gain_db / 20.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BusId, BusSpec, EndpointId, SendId, SinkId, SinkKind, SinkSpec, SourceId, SourceKind,
        SourceSpec,
    };

    fn source(id: &str) -> SourceSpec {
        SourceSpec {
            id: SourceId(id.into()),
            kind: SourceKind::DeviceCapture,
            endpoint_id: None,
            process_id: None,
            executable_path: None,
            stream_name: None,
            device_name: None,
            display_name: id.into(),
        }
    }
    fn bus(id: &str) -> BusSpec {
        BusSpec {
            id: BusId(id.into()),
            display_name: id.into(),
        }
    }
    fn sink(id: &str) -> SinkSpec {
        SinkSpec {
            id: SinkId(id.into()),
            endpoint_id: EndpointId(id.into()),
            display_name: id.into(),
            kind: SinkKind::Device,
            stream_name: None,
            remote_addr: None,
            device_name: None,
        }
    }
    fn source_send(id: &str, source_id: &str, bus_id: &str) -> SendSpec {
        SendSpec::SourceToBus {
            id: SendId(id.into()),
            source_id: SourceId(source_id.into()),
            bus_id: BusId(bus_id.into()),
            gain_db: 0.0,
            muted: false,
            enabled: true,
            channel_map: Vec::new(),
        }
    }
    fn bus_send(id: &str, bus_id: &str, sink_id: &str) -> SendSpec {
        SendSpec::BusToSink {
            id: SendId(id.into()),
            bus_id: BusId(bus_id.into()),
            sink_id: SinkId(sink_id.into()),
            gain_db: 0.0,
            muted: false,
            enabled: true,
            channel_map: Vec::new(),
        }
    }
    fn graph(sources: &[&str], buses: &[&str], sinks: &[&str], sends: Vec<SendSpec>) -> RouteGraph {
        RouteGraph {
            sources: sources.iter().map(|id| source(id)).collect(),
            buses: buses.iter().map(|id| bus(id)).collect(),
            sinks: sinks.iter().map(|id| sink(id)).collect(),
            sends,
            dsp: Default::default(),
        }
    }
    fn process(plan: &mut MixerPlan, sources: &[Vec<f32>]) -> Vec<Vec<f32>> {
        let source_refs: Vec<&[f32]> = sources.iter().map(Vec::as_slice).collect();
        let mut outputs = (0..plan.sink_count())
            .map(|_| vec![99.0; plan.block_frames() * plan.sink_channels()])
            .collect::<Vec<_>>();
        let mut sink_refs: Vec<&mut [f32]> = outputs.iter_mut().map(Vec::as_mut_slice).collect();
        plan.process(&source_refs, &mut sink_refs).unwrap();
        outputs
    }

    #[test]
    fn source_to_bus_then_bus_to_sink() {
        let mapped_graph = graph(
            &["source"],
            &["mix"],
            &["sink"],
            vec![
                source_send("source-mix", "source", "mix"),
                bus_send("mix-sink", "mix", "sink"),
            ],
        );
        let mut plan = MixerPlan::new(&mapped_graph, 2, 2, 2).unwrap();
        assert_eq!(
            process(&mut plan, &[vec![1.0, -2.0, 3.0, -4.0]]),
            vec![vec![1.0, -2.0, 3.0, -4.0]]
        );
    }

    #[test]
    fn accumulates_multiple_sources_in_one_bus() {
        let graph = graph(
            &["a", "b"],
            &["mix"],
            &["sink"],
            vec![
                source_send("a-mix", "a", "mix"),
                source_send("b-mix", "b", "mix"),
                bus_send("mix-sink", "mix", "sink"),
            ],
        );
        let mut plan = MixerPlan::new(&graph, 1, 1, 1).unwrap();
        assert_eq!(process(&mut plan, &[vec![0.5], vec![0.5]]), vec![vec![1.0]]);
    }

    #[test]
    fn fans_one_bus_out_to_multiple_sinks() {
        let graph = graph(
            &["source"],
            &["mix"],
            &["a", "b"],
            vec![
                source_send("source-mix", "source", "mix"),
                bus_send("mix-a", "mix", "a"),
                bus_send("mix-b", "mix", "b"),
            ],
        );
        let mut plan = MixerPlan::new(&graph, 1, 1, 1).unwrap();
        assert_eq!(
            process(&mut plan, &[vec![0.75]]),
            vec![vec![0.75], vec![0.75]]
        );
    }

    #[test]
    fn keeps_buses_isolated() {
        let graph = graph(
            &["a", "b"],
            &["mix-a", "mix-b"],
            &["sink-a", "sink-b"],
            vec![
                source_send("a-mix-a", "a", "mix-a"),
                source_send("b-mix-b", "b", "mix-b"),
                bus_send("mix-a-sink-a", "mix-a", "sink-a"),
                bus_send("mix-b-sink-b", "mix-b", "sink-b"),
            ],
        );
        let mut plan = MixerPlan::new(&graph, 1, 1, 1).unwrap();
        assert_eq!(
            process(&mut plan, &[vec![0.25], vec![0.75]]),
            vec![vec![0.25], vec![0.75]]
        );
    }

    #[test]
    fn gain_mute_enable_and_channel_map_apply_to_each_stage() {
        let mut first = source_send("source-mix", "source", "mix");
        if let SendSpec::SourceToBus {
            gain_db,
            channel_map,
            ..
        } = &mut first
        {
            *gain_db = 6.0206;
            *channel_map = vec![(0, 1), (1, 0)];
        }
        let mapped_graph = graph(
            &["source"],
            &["mix"],
            &["sink"],
            vec![first, bus_send("mix-sink", "mix", "sink")],
        );
        let mut plan = MixerPlan::new(&mapped_graph, 1, 2, 2).unwrap();
        let output = process(&mut plan, &[vec![1.0, 2.0]]);
        assert!((output[0][0] - 4.0).abs() < 0.0002);
        assert!((output[0][1] - 2.0).abs() < 0.0002);

        let mut muted = source_send("source-mix", "source", "mix");
        if let SendSpec::SourceToBus { muted, .. } = &mut muted {
            *muted = true;
        }
        let muted_graph = graph(
            &["source"],
            &["mix"],
            &["sink"],
            vec![muted, bus_send("mix-sink", "mix", "sink")],
        );
        let mut muted_plan = MixerPlan::new(&muted_graph, 1, 1, 1).unwrap();
        assert_eq!(process(&mut muted_plan, &[vec![1.0]]), vec![vec![0.0]]);

        let mut disabled = bus_send("mix-sink", "mix", "sink");
        if let SendSpec::BusToSink { enabled, .. } = &mut disabled {
            *enabled = false;
        }
        let disabled_graph = graph(
            &["source"],
            &["mix"],
            &["sink"],
            vec![source_send("source-mix", "source", "mix"), disabled],
        );
        let mut disabled_plan = MixerPlan::new(&disabled_graph, 1, 1, 1).unwrap();
        assert_eq!(process(&mut disabled_plan, &[vec![1.0]]), vec![vec![0.0]]);
    }

    #[test]
    fn rejects_invalid_mapping_and_block_boundaries() {
        let mut invalid = source_send("source-mix", "source", "mix");
        if let SendSpec::SourceToBus { channel_map, .. } = &mut invalid {
            *channel_map = vec![(2, 0)];
        }
        let invalid_graph = graph(&["source"], &["mix"], &["sink"], vec![invalid]);
        assert_eq!(
            MixerPlan::new(&invalid_graph, 1, 2, 2).unwrap_err(),
            MixerError::SourceChannelOutOfRange {
                send_index: 0,
                channel: 2,
                channels: 2
            }
        );

        let mut invalid_sink = bus_send("mix-sink", "mix", "sink");
        if let SendSpec::BusToSink { channel_map, .. } = &mut invalid_sink {
            *channel_map = vec![(0, 2)];
        }
        let invalid_sink_graph = graph(&["source"], &["mix"], &["sink"], vec![invalid_sink]);
        assert_eq!(
            MixerPlan::new(&invalid_sink_graph, 1, 2, 2).unwrap_err(),
            MixerError::SinkChannelOutOfRange {
                send_index: 0,
                channel: 2,
                channels: 2
            }
        );

        let graph = graph(
            &["source"],
            &["mix"],
            &["sink"],
            vec![
                source_send("source-mix", "source", "mix"),
                bus_send("mix-sink", "mix", "sink"),
            ],
        );
        let mut plan = MixerPlan::new(&graph, 2, 2, 2).unwrap();
        let source = vec![1.0, 2.0, 3.0];
        let source_refs = vec![source.as_slice()];
        let mut output = vec![0.0; 4];
        let mut sink_refs = vec![output.as_mut_slice()];
        assert_eq!(
            plan.process(&source_refs, &mut sink_refs).unwrap_err(),
            MixerError::SourceBlockUnaligned {
                index: 0,
                samples: 3,
                channels: 2
            }
        );
    }

    #[test]
    fn rejects_sample_count_overflow() {
        let graph = graph(&[], &[], &[], vec![]);
        assert_eq!(
            MixerPlan::new(&graph, usize::MAX, 2, 2).unwrap_err(),
            MixerError::BlockSampleCountOverflow
        );
    }

    #[test]
    fn rms_is_computed_per_channel_alongside_peaks() {
        let graph = graph(
            &["source"],
            &["mix"],
            &["sink"],
            vec![
                source_send("source-mix", "source", "mix"),
                bus_send("mix-sink", "mix", "sink"),
            ],
        );
        let mut plan = MixerPlan::new(&graph, 2, 2, 2).unwrap();
        // L 通道 [1.0, -1.0]（rms=1.0，peak=1.0）；R 通道全 0。
        let source = vec![1.0f32, 0.0, -1.0, 0.0];
        let source_refs = vec![source.as_slice()];
        let mut output = vec![0.0f32; 4];
        let mut sink_refs = vec![output.as_mut_slice()];
        plan.process(&source_refs, &mut sink_refs).unwrap();

        let rms = plan
            .send_rms()
            .iter()
            .find(|(id, _)| id.0 == "source-mix")
            .unwrap()
            .1;
        assert!((rms[0] - 1.0).abs() < 1e-6, "L rms={}", rms[0]);
        assert!(rms[1] < 1e-6, "R rms={}", rms[1]);

        let peaks = plan
            .send_peaks()
            .iter()
            .find(|(id, _)| id.0 == "source-mix")
            .unwrap()
            .1;
        assert!((peaks[0] - 1.0).abs() < 1e-6);
        assert!(peaks[1] < 1e-6);
    }

    #[test]
    fn muted_send_rms_is_zero() {
        let mut send = source_send("source-mix", "source", "mix");
        if let SendSpec::SourceToBus { muted, .. } = &mut send {
            *muted = true;
        }
        let graph = graph(
            &["source"],
            &["mix"],
            &["sink"],
            vec![send, bus_send("mix-sink", "mix", "sink")],
        );
        let mut plan = MixerPlan::new(&graph, 1, 1, 1).unwrap();
        process(&mut plan, &[vec![1.0]]);
        let rms = plan
            .send_rms()
            .iter()
            .find(|(id, _)| id.0 == "source-mix")
            .unwrap()
            .1;
        assert_eq!(rms, [0.0, 0.0]);
    }

    #[test]
    fn treats_short_source_as_silence_and_does_not_clip() {
        let graph = graph(
            &["a", "b"],
            &["mix"],
            &["sink"],
            vec![
                source_send("a-mix", "a", "mix"),
                source_send("b-mix", "b", "mix"),
                bus_send("mix-sink", "mix", "sink"),
            ],
        );
        let mut plan = MixerPlan::new(&graph, 2, 1, 1).unwrap();
        assert_eq!(
            process(&mut plan, &[vec![4.0], vec![1.0, 1.0]]),
            vec![vec![5.0, 1.0]]
        );
    }

    #[test]
    fn node_dsp_runs_on_source_bus_and_sink_and_preserves_state() {
        use crate::dsp_config::NodeDspConfig;
        let mut g = graph(
            &["src"],
            &["mix"],
            &["a", "b"],
            vec![
                source_send("s-m", "src", "mix"),
                bus_send("m-a", "mix", "a"),
                bus_send("m-b", "mix", "b"),
            ],
        );

        let mut sink_dsp = NodeDspConfig {
            enabled: true,
            ..Default::default()
        };
        sink_dsp.compressor.enabled = true;
        sink_dsp.compressor.ratio = 1.0;
        sink_dsp.compressor.makeup_db = 6.0;
        sink_dsp.compressor.limiter_enabled = false;
        g.dsp.set(DspNodeTarget::Sink, "a", sink_dsp);

        let mut bus_dsp = NodeDspConfig {
            enabled: true,
            ..Default::default()
        };
        bus_dsp.compressor.enabled = true;
        bus_dsp.compressor.ratio = 1.0;
        bus_dsp.compressor.makeup_db = -6.0;
        bus_dsp.compressor.limiter_enabled = false;
        g.dsp.set(DspNodeTarget::Bus, "mix", bus_dsp);

        let mut src_dsp = NodeDspConfig {
            enabled: true,
            ..Default::default()
        };
        src_dsp.hpf.enabled = true;
        src_dsp.hpf.freq_hz = 120.0;
        g.dsp.set(DspNodeTarget::Source, "src", src_dsp.clone());

        let mut plan = MixerPlan::new(&g, 4, 2, 2).unwrap();
        let input = vec![0.5_f32; 8];
        let out = process(&mut plan, &[input]);
        // bus_block 应包含 bus DSP 后的信号（< 0.5）；sink a 有 +6dB 补偿，显著大于 sink b。
        assert!(out[0][3].abs() > out[1][3].abs() * 1.8);
        assert!(plan.bus_block(0).unwrap()[3].abs() < 0.35);

        // 热更新仅调整 HPF 频率：通过 new_preserving_dsp 保留原有运行时状态。
        let mut g2 = g.clone();
        src_dsp.hpf.freq_hz = 140.0;
        g2.dsp.set(DspNodeTarget::Source, "src", src_dsp);
        let mut next = MixerPlan::new_preserving_dsp(&g2, 4, 2, 2, Some(&mut plan)).unwrap();
        assert_eq!(next.source_dsp[0].config().hpf.freq_hz, 140.0);
        let out2 = process(&mut next, &[vec![0.5_f32; 8]]);
        assert!(out2[0].iter().all(|s| s.is_finite()));
    }

    #[test]
    fn process_with_probe_taps_bypassed_source_bus_and_sink() {
        use crate::dsp_probe::DspProbeChannel;

        let g = graph(
            &["src"],
            &["mix"],
            &["out"],
            vec![
                source_send("s-m", "src", "mix"),
                bus_send("m-o", "mix", "out"),
            ],
        );
        let mut plan = MixerPlan::new(&g, 480, 2, 2).unwrap();
        let channel = DspProbeChannel::new();
        channel.set_mixer_running(true);
        let mut producer = channel.take_producer().unwrap();

        let src_data: Vec<f32> = (0..480 * 2)
            .map(|i| ((i / 2) as f32 * 0.13).sin() * 0.4)
            .collect();
        let source_refs = [src_data.as_slice()];

        for (target, node_id) in [
            (DspNodeTarget::Source, "src"),
            (DspNodeTarget::Bus, "mix"),
            (DspNodeTarget::Sink, "out"),
        ] {
            let probe_target = DspProbeTarget {
                target,
                node_id: node_id.into(),
            };
            channel.set_target(Some(probe_target.clone()));
            channel.set_target_matched(true);
            let slot = plan.resolve_probe_slot(&probe_target).unwrap();
            let mut sink_buf = vec![0.0_f32; 480 * 2];
            let mut sink_refs = [sink_buf.as_mut_slice()];
            plan.process_with_probe(&source_refs, &mut sink_refs, Some((slot, &mut producer)))
                .unwrap();
            let snap = channel.poll();
            assert!(snap.active);
            assert_eq!(snap.frames.len(), 1);
            assert!(snap.frames[0].pre_denoise_peak > 0.3);
            assert!(snap.spectrum_pre_db.iter().any(|&db| db > -60.0));
        }

        channel.return_producer(producer);
    }
}
