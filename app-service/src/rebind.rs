//! 硬件音频端点安全自动重绑：处理 USB / 声卡驱动（如 Thesycon TUSBAudio）在系统重启
//! 或重新枚举后重建 WASAPI `endpoint_id`（GUID）导致的“设备不可用”问题。
//!
//! 安全策略：
//! 1. 仅处理 `DeviceCapture` / `DeviceLoopback` 音源与 `SinkKind::Device` 输出；跳过进程回环与 VBAN。
//! 2. `endpoint_id` 仍在活跃列表时绝不重绑，仅在 `device_name` 为空时回填原始硬件名。
//! 3. `endpoint_id` 缺失时，先在流向与格式兼容的 `Active` 设备中按 `(device_name, flow)` 精确唯一匹配；
//!    若精确匹配 0 项，再按去除 Windows USB 枚举数字前缀（如 `3- Audient iD14` → `Audient iD14`）
//!    后的规范名唯一匹配。
//! 4. 任何阶段出现 `> 1` 项重名歧义或 `0` 项匹配时拒绝自动替换，保留原配置由用户手动重绑。

use std::collections::HashSet;

use loopmaster_audio_core::{EndpointId, RouteGraph, SinkKind, SourceKind};

use crate::{DeviceCompatibility, DeviceFlow, DeviceModel, DeviceStatus};

/// 自动重绑的节点类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReboundNodeKind {
    Source,
    Sink,
}

/// 单条硬件端点自动重绑记录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReboundEndpoint {
    pub node_kind: ReboundNodeKind,
    pub node_id: String,
    pub display_name: String,
    pub old_endpoint_id: EndpointId,
    pub new_endpoint_id: EndpointId,
    pub new_device_name: String,
}

/// 路由图端点对账与重绑结果摘要。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RebindReport {
    /// 成功自动重绑到新 `endpoint_id` 的硬件节点列表。
    pub rebound: Vec<ReboundEndpoint>,
    /// 已有 `endpoint_id` 有效、但顺带回填了缺失 `device_name` 的节点数。
    pub backfilled_names: usize,
}

impl RebindReport {
    /// 路由图是否发生任何字段变更（含重绑或 `device_name` 回填）。
    pub fn changed(&self) -> bool {
        !self.rebound.is_empty() || self.backfilled_names > 0
    }
}

/// 去掉字符串开头由 Windows USB 驱动生成的数字序号前缀（如 `"3- Audient iD14"` → `"Audient iD14"`）。
/// 仅匹配 `<数字>-` 后紧跟空白或非空设备名，避免误伤 `"2K USB Camera"` 等合法型号。
fn strip_usb_index_prefix(s: &str) -> &str {
    let trimmed = s.trim_start();
    let bytes = trimmed.as_bytes();
    let mut digits = 0;
    while digits < bytes.len() && bytes[digits].is_ascii_digit() {
        digits += 1;
    }
    if digits == 0 || digits >= bytes.len() || bytes[digits] != b'-' {
        return trimmed;
    }
    let after_dash = trimmed[digits + 1..].trim_start();
    if after_dash.is_empty() {
        trimmed
    } else {
        after_dash
    }
}

/// 规范化 Windows 音频设备友好名，忽略 USB 枚举序号前缀变化、大小写与多余空白。
///
/// 示例：
/// - `"Loop-back 1/2 (3- Audient iD14)"` -> `"loop-back 1/2 (audient id14)"`
/// - `"Analogue 3/4 (4- Audient iD14)"` -> `"analogue 3/4 (audient id14)"`
/// - `"麦克风 (2K USB Camera-Audio)"` -> `"麦克风 (2k usb camera-audio)"`
/// - `"Realtek Digital Output (Realtek(R) Audio)"` -> `"realtek digital output (realtek(r) audio)"`
pub fn normalize_usb_device_name(name: &str) -> String {
    let trimmed = name.trim();
    let normalized = if trimmed.ends_with(')') {
        // 从尾部向前寻找与末尾 `)` 配对的外层 `(`，正确保留内部嵌套括号如 `Realtek(R)`。
        let mut depth = 0usize;
        let mut open_idx = None;
        for (idx, ch) in trimmed.char_indices().rev() {
            match ch {
                ')' => depth += 1,
                '(' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        open_idx = Some(idx);
                        break;
                    }
                }
                _ => {}
            }
        }
        if let Some(open) = open_idx {
            let prefix = trimmed[..open].trim();
            let inner = strip_usb_index_prefix(&trimmed[open + 1..trimmed.len() - 1]);
            if prefix.is_empty() {
                format!("({inner})")
            } else {
                format!("{prefix} ({inner})")
            }
        } else {
            strip_usb_index_prefix(trimmed).to_owned()
        }
    } else {
        strip_usb_index_prefix(trimmed).to_owned()
    };

    // 折叠连续空白并转小写。
    let mut out = String::with_capacity(normalized.len());
    let mut prev_ws = false;
    for ch in normalized.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            prev_ws = false;
        }
    }
    out.trim().to_owned()
}

fn is_compatible_active(device: &DeviceModel, expected: DeviceFlow) -> bool {
    device.flow == expected
        && device.status == DeviceStatus::Active
        && matches!(
            (&device.compatibility, expected),
            (DeviceCompatibility::CaptureReady, DeviceFlow::Capture)
                | (DeviceCompatibility::RenderReady, DeviceFlow::Render)
        )
}

fn find_live_by_id<'a>(
    devices: &'a [DeviceModel],
    endpoint: &EndpointId,
    expected: DeviceFlow,
) -> Option<&'a DeviceModel> {
    devices
        .iter()
        .find(|d| d.flow == expected && d.id == *endpoint)
        .or_else(|| {
            devices
                .iter()
                .find(|d| d.flow == expected && d.id.0.eq_ignore_ascii_case(&endpoint.0))
        })
}

fn find_unique_rebind_target<'a>(
    devices: &'a [DeviceModel],
    expected: DeviceFlow,
    lookup_name: &str,
    used_endpoints: &HashSet<EndpointId>,
) -> Option<&'a DeviceModel> {
    let trimmed = lookup_name.trim();
    if trimmed.is_empty() {
        return None;
    }

    // 1. 优先精确友好名 + 流向唯一匹配。
    let exact: Vec<&DeviceModel> = devices
        .iter()
        .filter(|d| {
            is_compatible_active(d, expected) && d.name.trim().eq_ignore_ascii_case(trimmed)
        })
        .collect();
    if exact.len() == 1 {
        return (!used_endpoints.contains(&exact[0].id)).then_some(exact[0]);
    }
    if exact.len() > 1 {
        // 精确同名存在多个歧义设备：拒绝猜测，交由用户手动重绑。
        return None;
    }

    // 2. 回退到去除 USB 序号前缀后的规范名 + 流向唯一匹配。
    let norm = normalize_usb_device_name(trimmed);
    if norm.is_empty() {
        return None;
    }
    let normalized: Vec<&DeviceModel> = devices
        .iter()
        .filter(|d| is_compatible_active(d, expected) && normalize_usb_device_name(&d.name) == norm)
        .collect();
    if normalized.len() == 1 {
        return (!used_endpoints.contains(&normalized[0].id)).then_some(normalized[0]);
    }
    None
}

/// 判断是否应把节点的 `display_name` 同步为重绑后的新系统设备名：
/// 仅当用户从未自定义过显示名（显示名与旧设备名一致或仅差 USB 序号前缀）时同步，
/// 若用户手动重命名过卡片则保留自定义别名。
pub fn should_sync_display_name(
    display_name: &str,
    old_device_name: Option<&str>,
    new_device_name: &str,
) -> bool {
    match old_device_name {
        Some(old_dev) => display_name.trim().eq_ignore_ascii_case(old_dev.trim()),
        None => {
            normalize_usb_device_name(display_name) == normalize_usb_device_name(new_device_name)
        }
    }
}

/// 依据当前系统实时设备列表，对路由图中已失效的硬件端点执行安全自动重绑，
/// 并为旧配置回填 `device_name`。
pub fn rebind_graph_endpoints(graph: &mut RouteGraph, devices: &[DeviceModel]) -> RebindReport {
    let mut report = RebindReport::default();

    // 预收集当前仍存活的 source/sink endpoint，防止重绑产生 DuplicateSourceEndpoint / DuplicateSinkEndpoint。
    let mut used_source_endpoints: HashSet<EndpointId> = HashSet::new();
    for source in &mut graph.sources {
        let expected = match source.kind {
            SourceKind::DeviceCapture => DeviceFlow::Capture,
            SourceKind::DeviceLoopback => DeviceFlow::Render,
            SourceKind::ProcessLoopback | SourceKind::Vban => continue,
        };
        let Some(endpoint) = source.endpoint_id.clone() else {
            continue;
        };
        if let Some(live) = find_live_by_id(devices, &endpoint, expected) {
            if live.id != endpoint {
                source.endpoint_id = Some(live.id.clone());
                report.backfilled_names += 1;
            }
            if source.device_name.is_none() {
                source.device_name = Some(live.name.clone());
                report.backfilled_names += 1;
            }
            used_source_endpoints.insert(live.id.clone());
        }
    }

    for source in &mut graph.sources {
        let expected = match source.kind {
            SourceKind::DeviceCapture => DeviceFlow::Capture,
            SourceKind::DeviceLoopback => DeviceFlow::Render,
            SourceKind::ProcessLoopback | SourceKind::Vban => continue,
        };
        let Some(endpoint) = source.endpoint_id.clone() else {
            continue;
        };
        if used_source_endpoints.contains(&endpoint) {
            continue;
        }

        let lookup = source
            .device_name
            .as_deref()
            .unwrap_or(&source.display_name)
            .to_owned();
        if let Some(target) =
            find_unique_rebind_target(devices, expected, &lookup, &used_source_endpoints)
        {
            let sync_display = should_sync_display_name(
                &source.display_name,
                source.device_name.as_deref(),
                &target.name,
            );
            source.endpoint_id = Some(target.id.clone());
            source.device_name = Some(target.name.clone());
            if sync_display {
                source.display_name = target.name.clone();
            }
            used_source_endpoints.insert(target.id.clone());
            report.rebound.push(ReboundEndpoint {
                node_kind: ReboundNodeKind::Source,
                node_id: source.id.0.clone(),
                display_name: source.display_name.clone(),
                old_endpoint_id: endpoint,
                new_endpoint_id: target.id.clone(),
                new_device_name: target.name.clone(),
            });
        }
    }

    let mut used_sink_endpoints: HashSet<EndpointId> = HashSet::new();
    for sink in &mut graph.sinks {
        if sink.kind != SinkKind::Device {
            continue;
        }
        let endpoint = sink.endpoint_id.clone();
        if let Some(live) = find_live_by_id(devices, &endpoint, DeviceFlow::Render) {
            if live.id != endpoint {
                sink.endpoint_id = live.id.clone();
                report.backfilled_names += 1;
            }
            if sink.device_name.is_none() {
                sink.device_name = Some(live.name.clone());
                report.backfilled_names += 1;
            }
            used_sink_endpoints.insert(live.id.clone());
        }
    }

    for sink in &mut graph.sinks {
        if sink.kind != SinkKind::Device {
            continue;
        }
        let endpoint = sink.endpoint_id.clone();
        if used_sink_endpoints.contains(&endpoint) {
            continue;
        }

        let lookup = sink
            .device_name
            .as_deref()
            .unwrap_or(&sink.display_name)
            .to_owned();
        if let Some(target) =
            find_unique_rebind_target(devices, DeviceFlow::Render, &lookup, &used_sink_endpoints)
        {
            let sync_display = should_sync_display_name(
                &sink.display_name,
                sink.device_name.as_deref(),
                &target.name,
            );
            sink.endpoint_id = target.id.clone();
            sink.device_name = Some(target.name.clone());
            if sync_display {
                sink.display_name = target.name.clone();
            }
            used_sink_endpoints.insert(target.id.clone());
            report.rebound.push(ReboundEndpoint {
                node_kind: ReboundNodeKind::Sink,
                node_id: sink.id.0.clone(),
                display_name: sink.display_name.clone(),
                old_endpoint_id: endpoint,
                new_endpoint_id: target.id.clone(),
                new_device_name: target.name.clone(),
            });
        }
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DeviceCategory, DeviceFormatSupport};
    use loopmaster_audio_core::{SinkId, SinkSpec, SourceId, SourceSpec};

    fn device(id: &str, name: &str, flow: DeviceFlow, status: DeviceStatus) -> DeviceModel {
        let compatibility = if status == DeviceStatus::Unsupported {
            DeviceCompatibility::Unsupported {
                reason: "unsupported".into(),
            }
        } else {
            match flow {
                DeviceFlow::Capture => DeviceCompatibility::CaptureReady,
                DeviceFlow::Render => DeviceCompatibility::RenderReady,
            }
        };
        DeviceModel {
            id: EndpointId(id.into()),
            name: name.into(),
            flow,
            native_format: None,
            bits_per_sample: Some(32),
            channel_mask: Some(3),
            is_float: Some(true),
            is_pcm: Some(false),
            native_format_description: None,
            format_support: DeviceFormatSupport::Native,
            format_support_reason: String::new(),
            compatibility,
            status,
            category: DeviceCategory::classify(name, flow),
        }
    }

    fn capture_source(
        id: &str,
        endpoint: &str,
        display_name: &str,
        device_name: Option<&str>,
    ) -> SourceSpec {
        SourceSpec {
            id: SourceId(id.into()),
            kind: SourceKind::DeviceCapture,
            endpoint_id: Some(EndpointId(endpoint.into())),
            process_id: None,
            executable_path: None,
            stream_name: None,
            device_name: device_name.map(str::to_owned),
            display_name: display_name.into(),
        }
    }

    fn device_sink(
        id: &str,
        endpoint: &str,
        display_name: &str,
        device_name: Option<&str>,
    ) -> SinkSpec {
        SinkSpec {
            id: SinkId(id.into()),
            endpoint_id: EndpointId(endpoint.into()),
            display_name: display_name.into(),
            kind: SinkKind::Device,
            stream_name: None,
            remote_addr: None,
            device_name: device_name.map(str::to_owned),
        }
    }

    #[test]
    fn normalizes_windows_usb_index_prefixes_safely() {
        assert_eq!(
            normalize_usb_device_name("Loop-back 1/2 (3- Audient iD14)"),
            "loop-back 1/2 (audient id14)"
        );
        assert_eq!(
            normalize_usb_device_name("Loop-back 1/2 (12- Audient iD14)"),
            "loop-back 1/2 (audient id14)"
        );
        assert_eq!(
            normalize_usb_device_name("麦克风 (2K USB Camera-Audio)"),
            "麦克风 (2k usb camera-audio)"
        );
        assert_eq!(
            normalize_usb_device_name("Realtek Digital Output (Realtek(R) Audio)"),
            "realtek digital output (realtek(r) audio)"
        );
        assert_eq!(normalize_usb_device_name("3- Audient iD14"), "audient id14");
        assert_ne!(
            normalize_usb_device_name("Analogue 1/2 (3- Audient iD14)"),
            normalize_usb_device_name("Analogue 3/4 (3- Audient iD14)")
        );
    }

    #[test]
    fn rebinds_guid_churn_for_audient_capture_and_render_and_backfills_stable_devices() {
        let mut graph = RouteGraph {
            sources: vec![capture_source(
                "src-audient",
                "{0.0.1.00000000}.{old-loopback}",
                "Loop-back 1/2 (3- Audient iD14)",
                None,
            )],
            buses: Vec::new(),
            sinks: vec![
                device_sink(
                    "out-audient",
                    "{0.0.0.00000000}.{old-analogue}",
                    "Analogue 3/4 (3- Audient iD14)",
                    None,
                ),
                device_sink(
                    "out-mchose",
                    "{0.0.0.00000000}.{same-mchose}",
                    "扬声器 (MCHOSE R9)",
                    None,
                ),
            ],
            sends: Vec::new(),
            dsp: Default::default(),
        };

        let live = vec![
            device(
                "{0.0.1.00000000}.{new-loopback}",
                "Loop-back 1/2 (3- Audient iD14)",
                DeviceFlow::Capture,
                DeviceStatus::Active,
            ),
            device(
                "{0.0.0.00000000}.{new-analogue}",
                "Analogue 3/4 (3- Audient iD14)",
                DeviceFlow::Render,
                DeviceStatus::Active,
            ),
            device(
                "{0.0.0.00000000}.{same-mchose}",
                "扬声器 (MCHOSE R9)",
                DeviceFlow::Render,
                DeviceStatus::Active,
            ),
        ];

        let report = rebind_graph_endpoints(&mut graph, &live);
        assert_eq!(report.rebound.len(), 2);
        assert_eq!(report.backfilled_names, 1);
        assert_eq!(
            graph.sources[0].endpoint_id.as_ref().unwrap().0,
            "{0.0.1.00000000}.{new-loopback}"
        );
        assert_eq!(
            graph.sources[0].device_name.as_deref(),
            Some("Loop-back 1/2 (3- Audient iD14)")
        );
        assert_eq!(
            graph.sinks[0].endpoint_id.0,
            "{0.0.0.00000000}.{new-analogue}"
        );
        assert_eq!(
            graph.sinks[1].device_name.as_deref(),
            Some("扬声器 (MCHOSE R9)")
        );
    }

    #[test]
    fn rebinds_across_usb_port_prefix_shift_and_preserves_custom_display_name() {
        let mut graph = RouteGraph {
            sources: vec![capture_source(
                "src-renamed",
                "{0.0.1.00000000}.{old-1}",
                "我的声卡回环",
                Some("Loop-back 1/2 (3- Audient iD14)"),
            )],
            buses: Vec::new(),
            sinks: vec![device_sink(
                "out-default",
                "{0.0.0.00000000}.{old-2}",
                "Analogue 3/4 (3- Audient iD14)",
                Some("Analogue 3/4 (3- Audient iD14)"),
            )],
            sends: Vec::new(),
            dsp: Default::default(),
        };

        let live = vec![
            device(
                "{0.0.1.00000000}.{new-1}",
                "Loop-back 1/2 (4- Audient iD14)",
                DeviceFlow::Capture,
                DeviceStatus::Active,
            ),
            device(
                "{0.0.0.00000000}.{new-2}",
                "Analogue 3/4 (4- Audient iD14)",
                DeviceFlow::Render,
                DeviceStatus::Active,
            ),
        ];

        let report = rebind_graph_endpoints(&mut graph, &live);
        assert_eq!(report.rebound.len(), 2);
        // 自定义别名保留，但底层 device_name 同步为最新系统名。
        assert_eq!(graph.sources[0].display_name, "我的声卡回环");
        assert_eq!(
            graph.sources[0].device_name.as_deref(),
            Some("Loop-back 1/2 (4- Audient iD14)")
        );
        // 未自定义过显示名的节点，随 USB 前缀同步刷新。
        assert_eq!(
            graph.sinks[0].display_name,
            "Analogue 3/4 (4- Audient iD14)"
        );
        assert_eq!(
            graph.sinks[0].device_name.as_deref(),
            Some("Analogue 3/4 (4- Audient iD14)")
        );
    }

    #[test]
    fn isolates_capture_and_render_with_same_friendly_name() {
        let mut graph = RouteGraph {
            sources: vec![capture_source(
                "src-in",
                "{0.0.1.00000000}.{old-cap}",
                "Analogue 1/2 (3- Audient iD14)",
                None,
            )],
            buses: Vec::new(),
            sinks: vec![device_sink(
                "out-ren",
                "{0.0.0.00000000}.{old-ren}",
                "Analogue 1/2 (3- Audient iD14)",
                None,
            )],
            sends: Vec::new(),
            dsp: Default::default(),
        };

        let live = vec![
            device(
                "{0.0.1.00000000}.{new-cap}",
                "Analogue 1/2 (3- Audient iD14)",
                DeviceFlow::Capture,
                DeviceStatus::Active,
            ),
            device(
                "{0.0.0.00000000}.{new-ren}",
                "Analogue 1/2 (3- Audient iD14)",
                DeviceFlow::Render,
                DeviceStatus::Active,
            ),
        ];

        let report = rebind_graph_endpoints(&mut graph, &live);
        assert_eq!(report.rebound.len(), 2);
        assert_eq!(
            graph.sources[0].endpoint_id.as_ref().unwrap().0,
            "{0.0.1.00000000}.{new-cap}"
        );
        assert_eq!(graph.sinks[0].endpoint_id.0, "{0.0.0.00000000}.{new-ren}");
    }

    #[test]
    fn refuses_ambiguous_or_unavailable_candidates() {
        let mut graph = RouteGraph {
            sources: vec![capture_source(
                "src-dup",
                "{0.0.1.00000000}.{old-dup}",
                "USB Mic",
                None,
            )],
            buses: Vec::new(),
            sinks: vec![device_sink(
                "out-off",
                "{0.0.0.00000000}.{old-off}",
                "扬声器 (Offline)",
                None,
            )],
            sends: Vec::new(),
            dsp: Default::default(),
        };

        let live = vec![
            device(
                "{0.0.1.00000000}.{dup-a}",
                "USB Mic",
                DeviceFlow::Capture,
                DeviceStatus::Active,
            ),
            device(
                "{0.0.1.00000000}.{dup-b}",
                "USB Mic",
                DeviceFlow::Capture,
                DeviceStatus::Active,
            ),
            device(
                "{0.0.0.00000000}.{new-off}",
                "扬声器 (Offline)",
                DeviceFlow::Render,
                DeviceStatus::Unavailable,
            ),
        ];

        let report = rebind_graph_endpoints(&mut graph, &live);
        assert!(report.rebound.is_empty());
        assert_eq!(
            graph.sources[0].endpoint_id.as_ref().unwrap().0,
            "{0.0.1.00000000}.{old-dup}"
        );
        assert_eq!(graph.sinks[0].endpoint_id.0, "{0.0.0.00000000}.{old-off}");
    }

    #[test]
    fn skips_rebind_when_target_endpoint_already_bound_by_another_node() {
        let mut graph = RouteGraph {
            sources: vec![
                capture_source(
                    "src-stale",
                    "{0.0.1.00000000}.{old-guid}",
                    "Loop-back 1/2 (3- Audient iD14)",
                    None,
                ),
                capture_source(
                    "src-already-added",
                    "{0.0.1.00000000}.{new-guid}",
                    "Loop-back 1/2 (3- Audient iD14)",
                    None,
                ),
            ],
            buses: Vec::new(),
            sinks: Vec::new(),
            sends: Vec::new(),
            dsp: Default::default(),
        };
        let live = vec![device(
            "{0.0.1.00000000}.{new-guid}",
            "Loop-back 1/2 (3- Audient iD14)",
            DeviceFlow::Capture,
            DeviceStatus::Active,
        )];

        let report = rebind_graph_endpoints(&mut graph, &live);
        assert!(report.rebound.is_empty());
        assert!(graph.validate().is_ok());
        assert_eq!(
            graph.sources[0].endpoint_id.as_ref().unwrap().0,
            "{0.0.1.00000000}.{old-guid}"
        );
    }
}
