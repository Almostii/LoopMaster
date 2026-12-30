import { useEffect, useRef } from "react";
import {
  CHANNEL_MAP_PRESET_PAIRS,
  detectChannelMapPreset,
  type ChannelMapPreset,
} from "../lib";
import { useI18n, type MessageKey } from "../i18n";

/** Loopback 风格红/青胶囊 On-Off 开关 */
export function LoopToggle({
  checked,
  onChange,
  title,
}: {
  checked: boolean;
  onChange: (value: boolean) => void;
  title?: string;
}) {
  return (
    <label className="loopback-toggle" title={title}>
      <input
        type="checkbox"
        checked={checked}
        onChange={(e) => onChange(e.target.checked)}
      />
      <span className="toggle-pill">
        <span className="toggle-knob" />
      </span>
    </label>
  );
}

/** 双行电平表中的单个电平条（峰值驱动 + 衰减动画） */
export function VuMeter({
  level,
  label,
  align = "left",
  labelClass,
  peakHoldMs = 300,
  attack = 0.55,
  decay = 0.12,
}: {
  level: number; // 0..100
  label?: string;
  align?: "left" | "right";
  /** 自定义标签样式类（如输出通道的宽标签 "Channel 1 (L)"） */
  labelClass?: string;
  peakHoldMs?: number;
  attack?: number;
  decay?: number;
}) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const barRef = useRef<HTMLDivElement>(null);
  const stateRef = useRef({
    current: 0,
    peak: 0,
    peakTime: 0,
    target: 0,
  });
  const rafRef = useRef<number | null>(null);
  const startLoopRef = useRef<() => void>(() => {});

  useEffect(() => {
    const step = () => {
      const state = stateRef.current;
      const { target, current, peak, peakTime } = state;
      const now = performance.now();

      // Attack: 快速跟上新增峰值；Decay: 电平回落时较慢平滑下降。
      const movingUp = target > current;
      const factor = movingUp ? attack : decay;
      let next = current + (target - current) * factor;
      if (Math.abs(target - next) < 0.3) next = target;
      state.current = Math.min(100, Math.max(0, next));

      // Peak hold：新峰值立即刷新；旧峰值保持一段时间后跟随当前电平缓慢衰减。
      if (target > peak) {
        state.peak = target;
        state.peakTime = now;
      } else if (now - peakTime > peakHoldMs) {
        const peakNext = peak + (state.current - peak) * 0.12;
        state.peak = Math.max(state.current, Math.max(0, peakNext));
        if (state.peak < 0.05 && state.current === 0) state.peak = 0;
      }

      const bar = barRef.current;
      if (bar) {
        bar.style.width = `${state.current}%`;
      }

      // 归零静默后停止 rAF，待 level 再次非零变化时恢复，避免空闲常驻 60fps 唤醒。
      if (state.target === 0 && state.current === 0 && state.peak === 0) {
        rafRef.current = null;
        return;
      }

      rafRef.current = requestAnimationFrame(step);
    };

    const start = () => {
      if (rafRef.current !== null) return;
      rafRef.current = requestAnimationFrame(step);
    };
    startLoopRef.current = start;
    if (stateRef.current.target > 0 || stateRef.current.current > 0 || stateRef.current.peak > 0) {
      start();
    }

    return () => {
      if (rafRef.current !== null) {
        cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
    };
  }, [attack, decay, peakHoldMs]);

  useEffect(() => {
    const clamped = Number.isFinite(level) ? Math.min(100, Math.max(0, level)) : 0;
    stateRef.current.target = clamped;
    if (clamped > 0 || stateRef.current.current > 0 || stateRef.current.peak > 0) {
      startLoopRef.current();
    }
  }, [level]);

  const defaultLeft = "label-source";
  const defaultRight = "label-monitor";
  const leftCls = labelClass ?? defaultLeft;
  const rightCls = labelClass ?? defaultRight;

  return (
    <div
      ref={wrapRef}
      className={`channel-row ${align === "right" ? "channel-row-right" : ""}`}
    >
      {label && align === "left" && (
        <span className={`channel-label ${leftCls}`}>{label}</span>
      )}
      <div className="vu-meter-wrap">
        <div ref={barRef} className="vu-meter-bar" style={{ width: "0%" }} />
      </div>
      {label && align === "right" && (
        <span className={`channel-label ${rightCls}`}>{label}</span>
      )}
    </div>
  );
}

const CHANNEL_MAP_PRESETS: Array<{
  key: Exclude<ChannelMapPreset, "custom">;
  labelKey: MessageKey;
  titleKey: MessageKey;
}> = [
  { key: "stereo", labelKey: "channelMap.stereo", titleKey: "channelMap.stereoTitle" },
  { key: "left_mono", labelKey: "channelMap.leftMono", titleKey: "channelMap.leftMonoTitle" },
  { key: "right_mono", labelKey: "channelMap.rightMono", titleKey: "channelMap.rightMonoTitle" },
  { key: "swap", labelKey: "channelMap.swap", titleKey: "channelMap.swapTitle" },
];

/**
 * 单条 send 的立体声通道映射（channel map）选择器。
 *
 * 音频内核固定为 2 声道（0=L, 1=R），预设按钮严格产出合法映射对，
 * 避免越界通道索引触发引擎启动失败。
 */
export function ChannelMapEditor({
  channelMap,
  onChange,
}: {
  channelMap: [number, number][];
  onChange: (next: [number, number][]) => void;
}) {
  const { t } = useI18n();
  const active = detectChannelMapPreset(channelMap);

  return (
    <div className="channel-map-editor">
      <div className="channel-map-head">
        <span>{t("channelMap.title")}</span>
        {active === "custom" && (
          <span className="channel-map-custom-tag">{t("channelMap.custom")}</span>
        )}
      </div>
      <div className="channel-map-presets">
        {CHANNEL_MAP_PRESETS.map((preset) => (
          <button
            key={preset.key}
            type="button"
            className={`channel-map-pill ${active === preset.key ? "active" : ""}`}
            title={t(preset.titleKey)}
            onClick={(e) => {
              e.stopPropagation();
              if (active === preset.key) return;
              onChange(CHANNEL_MAP_PRESET_PAIRS[preset.key]);
            }}
          >
            {t(preset.labelKey)}
          </button>
        ))}
      </div>
    </div>
  );
}
