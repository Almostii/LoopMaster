import { useEffect, useRef, useState } from "react";

import { useRemoteI18n } from "../lib/i18n";
import { meterStore } from "../lib/meterStore";
import { MAX_GAIN_DB, MIN_GAIN_DB, dbToFaderPos, faderPosToDb } from "../lib/protocol";
import { VolumeOffIcon, VolumeOnIcon } from "./Icons";

const GAIN_SEND_INTERVAL_MS = 33;
const DOUBLE_TAP_MS = 300;
const DOUBLE_TAP_MAX_MOVE_PX = 10;
const UNITY_SNAP_DB = 0.35;
const UNITY_POS = 0.75;

export interface VolumeBarProps {
  sendId: string;
  gainDb: number;
  muted: boolean;
  disabled?: boolean;
  ariaLabel: string;
  onGainChange: (db: number) => void;
}

function formatDbLabel(db: number): string {
  if (db <= -59.5) return "−∞";
  if (Math.abs(db) < 0.05) return "0.0 dB";
  if (db > 0) return `+${db.toFixed(1)} dB`;
  return `−${Math.abs(db).toFixed(1)} dB`;
}

function prefersReducedMotion(): boolean {
  return typeof window !== "undefined" && Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);
}

/**
 * Apple 控制中心风格 · 液态玻璃竖向胶囊音量条：
 * - 无外置偏心刻度尺，严格居中对齐顶部 dB 胶囊与底部 MUTE 胶囊
 * - 100% 满宽液面填充（无侧缝、无凸起滑块），超 0 dB 平滑过渡琥珀液面
 * - 顶部/底部超拉阻尼弹性回弹（仅 GPU transform，零重型动画依赖）
 * - meterStore rAF 直驱全宽柔和信号光晕（零 React 30 Hz 重绘）
 */
export function VolumeBar({
  sendId,
  gainDb,
  muted,
  disabled = false,
  ariaLabel,
  onGainChange,
}: VolumeBarProps) {
  const { t } = useRemoteI18n();
  const [pos, setPos] = useState(() => dbToFaderPos(gainDb));
  const [isDragging, setIsDragging] = useState(false);
  const shellRef = useRef<HTMLDivElement | null>(null);
  const meterRef = useRef<HTMLDivElement | null>(null);
  const draggingRef = useRef(false);
  const dragRef = useRef({
    pointerId: -1,
    startX: 0,
    startY: 0,
    startPos: 0,
    trackSize: 220,
    moved: false,
    lastTapAt: 0,
    lastTapX: 0,
    lastTapY: 0,
    lastEmitAt: 0,
    pendingDb: null as number | null,
  });

  useEffect(() => {
    if (!draggingRef.current) {
      setPos(dbToFaderPos(gainDb));
    }
  }, [gainDb]);

  useEffect(() => {
    const el = meterRef.current;
    if (!el) return;
    return meterStore.subscribe(sendId, el, "vertical", muted || disabled);
  }, [sendId, muted, disabled]);

  const clearElasticTransform = () => {
    const el = shellRef.current;
    if (!el) return;
    el.style.transformOrigin = "";
    el.style.transform = "";
  };

  const applyElasticTransform = (rawPosUnclamped: number) => {
    const el = shellRef.current;
    if (!el || prefersReducedMotion()) return;
    if (rawPosUnclamped > 1) {
      const stretch = Math.tanh((rawPosUnclamped - 1) * 2.5) * 0.055;
      el.style.transformOrigin = "bottom center";
      el.style.transform = `scaleY(${(1 + stretch).toFixed(4)}) scaleX(${(1 - stretch * 0.4).toFixed(4)})`;
    } else if (rawPosUnclamped < 0) {
      const stretch = Math.tanh(-rawPosUnclamped * 2.5) * 0.055;
      el.style.transformOrigin = "top center";
      el.style.transform = `scaleY(${(1 + stretch).toFixed(4)}) scaleX(${(1 - stretch * 0.4).toFixed(4)})`;
    } else {
      el.style.transformOrigin = "center center";
      el.style.transform = "scale(1.03)";
    }
  };

  const commitGain = (nextDb: number, immediate: boolean) => {
    const clamped = Math.min(MAX_GAIN_DB, Math.max(MIN_GAIN_DB, nextDb));
    setPos(dbToFaderPos(clamped));
    if (immediate) {
      dragRef.current.lastEmitAt = performance.now();
      dragRef.current.pendingDb = null;
      onGainChange(clamped);
      return;
    }
    const now = performance.now();
    if (now - dragRef.current.lastEmitAt >= GAIN_SEND_INTERVAL_MS) {
      dragRef.current.lastEmitAt = now;
      dragRef.current.pendingDb = null;
      onGainChange(clamped);
    } else {
      dragRef.current.pendingDb = clamped;
    }
  };

  const finishDrag = (pointerId: number) => {
    if (pointerId !== dragRef.current.pointerId) return;
    draggingRef.current = false;
    dragRef.current.pointerId = -1;
    shellRef.current?.classList.remove("is-dragging");
    clearElasticTransform();
    setIsDragging(false);
    if (dragRef.current.pendingDb !== null && !disabled) {
      const flushDb = dragRef.current.pendingDb;
      dragRef.current.pendingDb = null;
      onGainChange(flushDb);
    }
  };

  const onPointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
    if (disabled || (event.pointerType === "mouse" && event.button !== 0)) return;
    const now = performance.now();
    const d = dragRef.current;
    const isDoubleTap =
      d.lastTapAt > 0 &&
      now - d.lastTapAt < DOUBLE_TAP_MS &&
      Math.hypot(event.clientX - d.lastTapX, event.clientY - d.lastTapY) < DOUBLE_TAP_MAX_MOVE_PX;

    if (isDoubleTap) {
      d.lastTapAt = 0;
      d.pointerId = -1;
      d.pendingDb = null;
      draggingRef.current = false;
      shellRef.current?.classList.remove("is-dragging");
      clearElasticTransform();
      setIsDragging(false);
      setPos(UNITY_POS);
      onGainChange(0);
      return;
    }

    const rect = event.currentTarget.getBoundingClientRect();
    d.trackSize = Math.max(1, rect.height);
    d.pointerId = event.pointerId;
    d.startX = event.clientX;
    d.startY = event.clientY;
    d.startPos = pos;
    d.moved = false;
    d.lastTapAt = now;
    d.lastTapX = event.clientX;
    d.lastTapY = event.clientY;
    d.lastEmitAt = 0;
    d.pendingDb = null;

    draggingRef.current = true;
    event.currentTarget.classList.add("is-dragging");
    applyElasticTransform(pos);
    setIsDragging(true);
    try {
      event.currentTarget.setPointerCapture(event.pointerId);
    } catch {
      // 部分环境下 pointer capture 不可用时继续走默认事件流
    }
  };

  const onPointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    const d = dragRef.current;
    if (disabled || !draggingRef.current || event.pointerId !== d.pointerId) return;

    const travel = Math.hypot(event.clientX - d.startX, event.clientY - d.startY);
    if (travel >= DOUBLE_TAP_MAX_MOVE_PX && !d.moved) {
      d.moved = true;
      d.lastTapAt = 0;
    }

    const delta = (d.startY - event.clientY) / d.trackSize;
    const rawPosUnclamped = d.startPos + delta;
    applyElasticTransform(rawPosUnclamped);

    const rawPos = Math.min(1, Math.max(0, rawPosUnclamped));
    const rawDb = faderPosToDb(rawPos);
    const snapped = Math.abs(rawDb) <= UNITY_SNAP_DB;
    const nextDb = snapped ? 0 : rawDb;
    const nextPos = snapped ? UNITY_POS : rawPos;

    setPos(nextPos);
    const now = performance.now();
    if (now - d.lastEmitAt >= GAIN_SEND_INTERVAL_MS) {
      d.lastEmitAt = now;
      d.pendingDb = null;
      onGainChange(nextDb);
    } else {
      d.pendingDb = nextDb;
    }
  };

  const onPointerUp = (event: React.PointerEvent<HTMLDivElement>) => {
    finishDrag(event.pointerId);
  };

  const onKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (disabled) return;
    const currentDb = faderPosToDb(pos);
    const step = event.shiftKey ? 0.5 : 1;
    let nextDb: number | null = null;

    switch (event.key) {
      case "ArrowUp":
      case "ArrowRight":
        nextDb = Math.min(MAX_GAIN_DB, currentDb + step);
        break;
      case "ArrowDown":
      case "ArrowLeft":
        nextDb = Math.max(MIN_GAIN_DB, currentDb - step);
        break;
      case "Home":
        nextDb = MIN_GAIN_DB;
        break;
      case "End":
        nextDb = MAX_GAIN_DB;
        break;
      case "0":
        nextDb = 0;
        break;
      default:
        return;
    }

    event.preventDefault();
    const snappedDb = Math.abs(nextDb) <= 0.05 ? 0 : nextDb;
    commitGain(snappedDb, true);
  };

  const db = isDragging
    ? Math.abs(pos - UNITY_POS) < 0.0001
      ? 0
      : faderPosToDb(pos)
    : gainDb;
  const pct = pos * 100;
  const basePct = Math.min(pct, 75);
  const boostPct = Math.max(0, pct - 75);
  const isBoost = boostPct > 0.05;
  const isUnity = Math.abs(db) < 0.05;
  const isSilent = muted || db <= -59.5;
  const glyphOverFill = pct >= 18 && !muted;
  const labelText = formatDbLabel(db);

  const unitClasses = [
    "capsule-unit",
    muted ? "is-muted" : "",
    isBoost && !muted ? "is-boost" : "",
    isUnity && !muted ? "is-unity" : "",
    disabled ? "is-disabled" : "",
    isDragging ? "is-dragging" : "",
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <div className={unitClasses}>
      <div className="capsule-readout">{labelText}</div>

      <div
        ref={shellRef}
        className={`capsule-shell ${isDragging ? "is-dragging" : ""}`}
        role="slider"
        tabIndex={disabled ? -1 : 0}
        aria-label={ariaLabel}
        aria-orientation="vertical"
        aria-valuemin={MIN_GAIN_DB}
        aria-valuemax={MAX_GAIN_DB}
        aria-valuenow={Number(db.toFixed(1))}
        aria-valuetext={db <= -59.5 ? t("strip.infinityMute") : labelText}
        aria-disabled={disabled || undefined}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onKeyDown={onKeyDown}
      >
        <div className="capsule-fill" style={{ height: `${basePct}%` }} aria-hidden="true" />
        <div className="capsule-boost" style={{ height: `${boostPct}%` }} aria-hidden="true" />
        <div className="capsule-meter" ref={meterRef} aria-hidden="true" />
        <div className="capsule-unity-line" aria-hidden="true" />
        <div
          className={`capsule-level-line ${pct <= 0.5 ? "is-hidden" : ""}`}
          style={{ bottom: `${pct}%` }}
          aria-hidden="true"
        />
        <div
          className={`capsule-glyph ${glyphOverFill ? "has-fill" : ""}`}
          aria-hidden="true"
        >
          {isSilent ? (
            <VolumeOffIcon className="capsule-glyph-icon" />
          ) : (
            <VolumeOnIcon className="capsule-glyph-icon" />
          )}
        </div>
      </div>
    </div>
  );
}
