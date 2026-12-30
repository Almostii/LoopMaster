import { useEffect, useRef, useState } from "react";
import { useI18n } from "../../i18n";
import { evaluateCompressorOutputDb } from "../../lib/dspMath";
import type { NodeDspConfig } from "../../types";
import {
  readCanvasTheme,
  subscribeTelemetry,
  syncCanvasSize,
  TELEMETRY_HISTORY_MAX,
  type DspTelemetryStore,
} from "./telemetry";

const MIN_DB = -60;
const MAX_DB = 0;
const GR_RANGE_DB = 24;
const DB_TICKS = [-48, -36, -24, -12, 0];

function formatSignedDb(db: number): string {
  const fixed = db.toFixed(1);
  return db > 0.04 ? `+${fixed} dB` : `${fixed === "-0.0" ? "0.0" : fixed} dB`;
}

function dbNorm(db: number): number {
  return Math.min(Math.max((db - MIN_DB) / (MAX_DB - MIN_DB), 0), 1);
}

export default function CompressorWorkspace({
  draft,
  engineRunning,
  telemetryStore,
  onCommit,
  onDragStateChange,
}: {
  draft: NodeDspConfig;
  engineRunning: boolean;
  telemetryStore: DspTelemetryStore;
  onCommit: (
    updater: (next: NodeDspConfig) => void,
    options?: { immediate?: boolean; noticeText?: string },
  ) => void;
  onDragStateChange: (dragging: boolean) => void;
}) {
  const { t } = useI18n();
  const curveCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const meterCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const draftRef = useRef(draft);
  draftRef.current = draft;
  const draggingThreshRef = useRef(false);
  const [draggingThresh, setDraggingThresh] = useState(false);

  useEffect(() => {
    onDragStateChange(draggingThresh);
  }, [draggingThresh, onDragStateChange]);

  useEffect(() => () => onDragStateChange(false), [onDragStateChange]);

  // 左侧：交互式传输曲线 + 实时发光工作点尾迹
  useEffect(() => {
    const canvas = curveCanvasRef.current;
    if (!canvas) return;

    const padL = 32;
    const padR = 12;
    const padT = 16;
    const padB = 22;

    const draw = () => {
      const sized = syncCanvasSize(canvas);
      if (!sized) return;
      const { width, height, ctx } = sized;
      const theme = readCanvasTheme();
      const comp = draftRef.current.compressor;
      const pw = Math.max(40, width - padL - padR);
      const ph = Math.max(40, height - padT - padB);
      const toX = (db: number) => padL + dbNorm(db) * pw;
      const toY = (db: number) => padT + (1 - dbNorm(db)) * ph;

      ctx.clearRect(0, 0, width, height);

      // 网格与刻度
      ctx.font = "9.5px system-ui, -apple-system, sans-serif";
      ctx.strokeStyle = theme.border;
      ctx.lineWidth = 1;
      for (const tick of DB_TICKS) {
        const x = toX(tick);
        const y = toY(tick);
        ctx.beginPath();
        ctx.moveTo(x, padT);
        ctx.lineTo(x, padT + ph);
        ctx.moveTo(padL, y);
        ctx.lineTo(padL + pw, y);
        ctx.stroke();

        ctx.fillStyle = theme.textMuted;
        ctx.textAlign = "right";
        ctx.textBaseline = "middle";
        ctx.fillText(`${tick}`, padL - 5, y);

        ctx.textAlign = "center";
        ctx.textBaseline = "top";
        ctx.fillText(`${tick}`, x, padT + ph + 5);
      }

      // 1:1 虚线参考线
      ctx.save();
      ctx.strokeStyle = theme.isDark
        ? "rgba(255,255,255,0.18)"
        : "rgba(0,0,0,0.16)";
      ctx.lineWidth = 1.1;
      ctx.setLineDash([4, 4]);
      ctx.beginPath();
      ctx.moveTo(toX(MIN_DB), toY(MIN_DB));
      ctx.lineTo(toX(MAX_DB), toY(MAX_DB));
      ctx.stroke();
      ctx.restore();

      // 软限幅上限水平虚线
      if (comp.limiter_enabled) {
        const ceilY = toY(comp.limiter_ceiling_db);
        ctx.save();
        ctx.strokeStyle = `rgba(${theme.dangerRgb}, 0.58)`;
        ctx.lineWidth = 1.1;
        ctx.setLineDash([4, 3]);
        ctx.beginPath();
        ctx.moveTo(padL, ceilY);
        ctx.lineTo(padL + pw, ceilY);
        ctx.stroke();
        ctx.restore();
      }

      // 传输曲线（压缩启用时高亮湖青色，未启用时低对比预演）
      const steps = 96;
      ctx.save();
      ctx.beginPath();
      ctx.rect(padL, padT, pw, ph);
      ctx.clip();

      // 阈值以上淡色填充区
      ctx.beginPath();
      ctx.moveTo(toX(MIN_DB), toY(MIN_DB));
      for (let i = 0; i <= steps; i++) {
        const inDb = MIN_DB + (i / steps) * (MAX_DB - MIN_DB);
        const outDb = evaluateCompressorOutputDb(comp, inDb);
        ctx.lineTo(toX(inDb), toY(outDb));
      }
      ctx.lineTo(toX(MAX_DB), toY(MAX_DB));
      ctx.closePath();
      ctx.fillStyle = comp.enabled
        ? `rgba(${theme.primaryRgb}, ${theme.isDark ? 0.14 : 0.1})`
        : theme.isDark
          ? "rgba(255,255,255,0.035)"
          : "rgba(0,0,0,0.03)";
      ctx.fill();

      // 传输主线
      ctx.beginPath();
      for (let i = 0; i <= steps; i++) {
        const inDb = MIN_DB + (i / steps) * (MAX_DB - MIN_DB);
        const outDb = evaluateCompressorOutputDb(comp, inDb);
        const x = toX(inDb);
        const y = toY(outDb);
        if (i === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      }
      ctx.strokeStyle = comp.enabled ? theme.primary : theme.textMuted;
      ctx.lineWidth = comp.enabled ? 2.1 : 1.5;
      ctx.stroke();
      ctx.restore();

      // 可拖拽阈值控制点
      const threshX = toX(comp.threshold_db);
      const threshY = toY(evaluateCompressorOutputDb(comp, comp.threshold_db));
      ctx.beginPath();
      ctx.arc(threshX, threshY, 5.5, 0, Math.PI * 2);
      ctx.fillStyle = comp.enabled ? theme.primary : theme.cardBg;
      ctx.strokeStyle = comp.enabled ? theme.cardBg : theme.textSecondary;
      ctx.lineWidth = 2;
      ctx.fill();
      ctx.stroke();

      // 实时工作点与最近 10 帧尾迹
      const history = telemetryStore.history;
      if (telemetryStore.active && history.length > 0) {
        const trailLen = Math.min(history.length, 10);
        for (let k = trailLen - 1; k >= 0; k--) {
          const f = history[history.length - 1 - k];
          const px = toX(f.comp_in_db);
          const py = toY(f.comp_out_db);
          const alpha = k === 0 ? 1 : (1 - k / trailLen) * 0.45;
          const colorRgb = f.limiter_active
            ? theme.dangerRgb
            : f.comp_gr_db < -0.4
              ? theme.warnRgb
              : theme.primaryRgb;

          if (k === 0) {
            // 发光外环
            ctx.beginPath();
            ctx.arc(px, py, 9, 0, Math.PI * 2);
            ctx.fillStyle = `rgba(${colorRgb}, 0.25)`;
            ctx.fill();
          }
          ctx.beginPath();
          ctx.arc(px, py, k === 0 ? 4.4 : 2.6, 0, Math.PI * 2);
          ctx.fillStyle = `rgba(${colorRgb}, ${alpha})`;
          ctx.fill();
          if (k === 0) {
            ctx.strokeStyle = theme.cardBg;
            ctx.lineWidth = 1.4;
            ctx.stroke();
          }
        }
      }
    };

    draw();
    const unsub = subscribeTelemetry(telemetryStore, draw);
    const ro = new ResizeObserver(draw);
    ro.observe(canvas);
    return () => {
      unsub();
      ro.disconnect();
    };
  }, [telemetryStore, draft.compressor]);

  // 右侧：2.2s 动态 + 自顶向下 GR 衰减带 + 纵向 IN / GR / OUT 精度表头 + LIM 灯
  useEffect(() => {
    const canvas = meterCanvasRef.current;
    if (!canvas) return;

    const padL = 10;
    const padT = 16;
    const padB = 22;
    const meterAreaW = 86;

    const draw = () => {
      const sized = syncCanvasSize(canvas);
      if (!sized) return;
      const { width, height, ctx } = sized;
      const theme = readCanvasTheme();
      const plotW = Math.max(40, width - padL - meterAreaW - 10);
      const ph = Math.max(40, height - padT - padB);
      const toY = (db: number) => padT + (1 - dbNorm(db)) * ph;

      ctx.clearRect(0, 0, width, height);

      // 背景水平参考线
      ctx.strokeStyle = theme.border;
      ctx.lineWidth = 1;
      for (const tick of DB_TICKS) {
        const y = toY(tick);
        ctx.beginPath();
        ctx.moveTo(padL, y);
        ctx.lineTo(padL + plotW, y);
        ctx.stroke();
      }

      const history = telemetryStore.history;
      if (telemetryStore.active && history.length > 0) {
        const n = history.length;
        const stepX = plotW / (TELEMETRY_HISTORY_MAX - 1);
        const startX = padL + (TELEMETRY_HISTORY_MAX - n) * stepX;

        // 自顶向下暖琥珀 GR 衰减带（0 .. -24 dB）
        ctx.beginPath();
        ctx.moveTo(startX, padT);
        for (let i = 0; i < n; i++) {
          const gr = Math.min(Math.max(-history[i].comp_gr_db, 0), GR_RANGE_DB);
          const y = padT + (gr / GR_RANGE_DB) * ph * 0.78;
          ctx.lineTo(startX + i * stepX, y);
        }
        ctx.lineTo(startX + (n - 1) * stepX, padT);
        ctx.closePath();
        ctx.fillStyle = `rgba(${theme.warnRgb}, ${theme.isDark ? 0.34 : 0.28})`;
        ctx.fill();

        // 输入曲线（淡灰）
        ctx.beginPath();
        for (let i = 0; i < n; i++) {
          const x = startX + i * stepX;
          const y = toY(history[i].comp_in_db);
          if (i === 0) ctx.moveTo(x, y);
          else ctx.lineTo(x, y);
        }
        ctx.strokeStyle = theme.isDark
          ? "rgba(190,190,198,0.45)"
          : "rgba(110,110,115,0.42)";
        ctx.lineWidth = 1.2;
        ctx.stroke();

        // 输出曲线（湖青）
        ctx.beginPath();
        for (let i = 0; i < n; i++) {
          const x = startX + i * stepX;
          const y = toY(history[i].comp_out_db);
          if (i === 0) ctx.moveTo(x, y);
          else ctx.lineTo(x, y);
        }
        ctx.strokeStyle = theme.primary;
        ctx.lineWidth = 1.5;
        ctx.stroke();
      }

      // 分隔线
      const sepX = padL + plotW + 6;
      ctx.strokeStyle = theme.border;
      ctx.beginPath();
      ctx.moveTo(sepX, padT - 4);
      ctx.lineTo(sepX, padT + ph + 10);
      ctx.stroke();

      // 纵向 IN / GR / OUT 电平表 + LIM 限幅灯
      const latest = telemetryStore.active ? telemetryStore.latestFrame : null;
      const inDb = latest ? latest.comp_in_db : MIN_DB;
      const outDb = latest ? latest.comp_out_db : MIN_DB;
      const grDb = latest ? latest.comp_gr_db : 0;
      const limHit = latest ? latest.limiter_active : false;

      const barW = 12;
      const barGap = 13;
      const baseX = sepX + 10;
      const cols = [
        { label: "IN", val: inDb, ratio: dbNorm(inDb), color: theme.isDark ? "#9ca3af" : "#78716c", topDown: false },
        { label: "GR", val: grDb, ratio: Math.min(Math.max(-grDb / GR_RANGE_DB, 0), 1), color: `rgb(${theme.warnRgb})`, topDown: true },
        { label: "OUT", val: outDb, ratio: dbNorm(outDb), color: limHit ? `rgb(${theme.dangerRgb})` : theme.primary, topDown: false },
      ];

      // 顶部 LIM 微灯
      ctx.font = "700 8.5px system-ui, -apple-system, sans-serif";
      ctx.textAlign = "right";
      ctx.textBaseline = "middle";
      const limX = width - 8;
      ctx.fillStyle = limHit ? `rgb(${theme.dangerRgb})` : theme.textMuted;
      ctx.globalAlpha = limHit ? 1 : 0.55;
      ctx.fillText("LIM", limX, 8);
      ctx.beginPath();
      ctx.arc(limX - 20, 8, 2.8, 0, Math.PI * 2);
      ctx.fill();
      ctx.globalAlpha = 1;

      cols.forEach((col, i) => {
        const bx = baseX + i * (barW + barGap);
        ctx.fillStyle = theme.isDark
          ? "rgba(255,255,255,0.08)"
          : "rgba(0,0,0,0.075)";
        ctx.beginPath();
        ctx.roundRect(bx, padT, barW, ph, 4);
        ctx.fill();

        const fillH = Math.max(0, col.ratio * ph);
        if (fillH > 0.5) {
          ctx.fillStyle = col.color;
          ctx.beginPath();
          if (col.topDown) {
            ctx.roundRect(bx, padT, barW, fillH, 4);
          } else {
            ctx.roundRect(bx, padT + ph - fillH, barW, fillH, 4);
          }
          ctx.fill();
        }

        ctx.font = "600 9px system-ui, -apple-system, sans-serif";
        ctx.textAlign = "center";
        ctx.textBaseline = "top";
        ctx.fillStyle = theme.textSecondary;
        ctx.fillText(col.label, bx + barW * 0.5, padT + ph + 5);
      });

      // 底部时序图例
      ctx.font = "9.5px system-ui, -apple-system, sans-serif";
      ctx.textAlign = "left";
      ctx.textBaseline = "top";
      ctx.fillStyle = theme.textMuted;
      ctx.fillText(t("dsp.comp.timelineLegend"), padL, padT + ph + 5);
    };

    draw();
    const unsub = subscribeTelemetry(telemetryStore, draw);
    const ro = new ResizeObserver(draw);
    ro.observe(canvas);
    return () => {
      unsub();
      ro.disconnect();
    };
  }, [telemetryStore, t]);

  function pointerToThresholdDb(clientX: number): number | null {
    const canvas = curveCanvasRef.current;
    if (!canvas) return null;
    const rect = canvas.getBoundingClientRect();
    const padL = 32;
    const padR = 12;
    const pw = Math.max(40, rect.width - padL - padR);
    const ratio = Math.min(Math.max((clientX - rect.left - padL) / pw, 0), 1);
    return Math.round(MIN_DB + ratio * (MAX_DB - MIN_DB));
  }

  function handleCurvePointerDown(e: React.PointerEvent<HTMLCanvasElement>) {
    e.preventDefault();
    draggingThreshRef.current = true;
    setDraggingThresh(true);
    e.currentTarget.setPointerCapture(e.pointerId);
    const nextDb = pointerToThresholdDb(e.clientX);
    if (nextDb !== null) {
      onCommit((next) => {
        next.enabled = true;
        next.compressor.enabled = true;
        next.compressor.threshold_db = nextDb;
      });
    }
  }

  function handleCurvePointerMove(e: React.PointerEvent<HTMLCanvasElement>) {
    if (!draggingThreshRef.current) return;
    const nextDb = pointerToThresholdDb(e.clientX);
    if (nextDb !== null) {
      onCommit((next) => {
        next.compressor.threshold_db = nextDb;
      });
    }
  }

  function handleCurvePointerUp(e: React.PointerEvent<HTMLCanvasElement>) {
    if (!draggingThreshRef.current) return;
    draggingThreshRef.current = false;
    setDraggingThresh(false);
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
  }

  return (
    <div className="dsp-workspace-stack">
      {/* 左右双面板可视化舞台 */}
      <div className="dsp-comp-stage-grid">
        <div className="dsp-stage dsp-comp-curve-stage">
          <span className="dsp-stage-caption">{t("dsp.comp.curveCaption")}</span>
          <canvas
            ref={curveCanvasRef}
            className="dsp-comp-canvas is-thresh-draggable"
            onPointerDown={handleCurvePointerDown}
            onPointerMove={handleCurvePointerMove}
            onPointerUp={handleCurvePointerUp}
            onPointerCancel={handleCurvePointerUp}
          />
        </div>
        <div className="dsp-stage dsp-comp-meter-stage">
          <span className="dsp-stage-caption">
            {engineRunning
              ? t("dsp.comp.meterCaptionRunning")
              : t("dsp.comp.meterCaptionOffline")}
          </span>
          <canvas ref={meterCanvasRef} className="dsp-comp-canvas" />
        </div>
      </div>

      {/* 底部单卡紧凑参数区 */}
      <section className="dsp-module">
        <div className="dsp-module-head">
          <div className="dsp-module-title-wrap">
            <span className="dsp-module-title">{t("dsp.comp.title")}</span>
            <span className="dsp-tag">0 ms</span>
          </div>
          <label className="switch switch-sm">
            <input
              type="checkbox"
              checked={draft.compressor.enabled}
              onChange={(e) =>
                onCommit(
                  (next) => {
                    next.compressor.enabled = e.target.checked;
                    if (e.target.checked) next.enabled = true;
                  },
                  { immediate: true },
                )
              }
            />
            <span className="slider-round" />
          </label>
        </div>

        <div className="dsp-param-grid-3">
          <label className="dsp-slider-field">
            <span className="dsp-slider-meta">
              <span>{t("dsp.comp.threshold")}</span>
              <span className="dsp-val">
                {draft.compressor.threshold_db.toFixed(0)} dB
              </span>
            </span>
            <input
              type="range"
              className="device-slider"
              min={-60}
              max={0}
              step={1}
              value={draft.compressor.threshold_db}
              onChange={(e) =>
                onCommit((next) => {
                  next.compressor.threshold_db = Number(e.target.value);
                })
              }
            />
          </label>
          <label className="dsp-slider-field">
            <span className="dsp-slider-meta">
              <span>{t("dsp.comp.ratio")}</span>
              <span className="dsp-val">
                {draft.compressor.ratio.toFixed(1)}:1
              </span>
            </span>
            <input
              type="range"
              className="device-slider"
              min={1}
              max={20}
              step={0.5}
              value={draft.compressor.ratio}
              onChange={(e) =>
                onCommit((next) => {
                  next.compressor.ratio = Number(e.target.value);
                })
              }
            />
          </label>
          <label className="dsp-slider-field">
            <span className="dsp-slider-meta">
              <span>{t("dsp.comp.knee")}</span>
              <span className="dsp-val">
                {draft.compressor.knee_db.toFixed(0)} dB
              </span>
            </span>
            <input
              type="range"
              className="device-slider"
              min={0}
              max={24}
              step={1}
              value={draft.compressor.knee_db}
              onChange={(e) =>
                onCommit((next) => {
                  next.compressor.knee_db = Number(e.target.value);
                })
              }
            />
          </label>
          <label className="dsp-slider-field">
            <span className="dsp-slider-meta">
              <span>{t("dsp.comp.attack")}</span>
              <span className="dsp-val">
                {draft.compressor.attack_ms.toFixed(1)} ms
              </span>
            </span>
            <input
              type="range"
              className="device-slider"
              min={0.5}
              max={200}
              step={0.5}
              value={draft.compressor.attack_ms}
              onChange={(e) =>
                onCommit((next) => {
                  next.compressor.attack_ms = Number(e.target.value);
                })
              }
            />
          </label>
          <label className="dsp-slider-field">
            <span className="dsp-slider-meta">
              <span>{t("dsp.comp.release")}</span>
              <span className="dsp-val">
                {Math.round(draft.compressor.release_ms)} ms
              </span>
            </span>
            <input
              type="range"
              className="device-slider"
              min={10}
              max={1000}
              step={5}
              value={draft.compressor.release_ms}
              onChange={(e) =>
                onCommit((next) => {
                  next.compressor.release_ms = Number(e.target.value);
                })
              }
            />
          </label>
          <label className="dsp-slider-field">
            <span className="dsp-slider-meta">
              <span>{t("dsp.comp.makeup")}</span>
              <span className="dsp-val">
                {formatSignedDb(draft.compressor.makeup_db)}
              </span>
            </span>
            <input
              type="range"
              className="device-slider"
              min={-12}
              max={24}
              step={0.5}
              value={draft.compressor.makeup_db}
              onChange={(e) =>
                onCommit((next) => {
                  next.compressor.makeup_db = Number(e.target.value);
                })
              }
            />
          </label>
        </div>

        <div className="dsp-limiter-row">
          <label className="dsp-inline-check is-compact">
            <input
              type="checkbox"
              checked={draft.compressor.limiter_enabled}
              onChange={(e) =>
                onCommit(
                  (next) => {
                    next.compressor.limiter_enabled = e.target.checked;
                  },
                  { immediate: true },
                )
              }
            />
            <span>{t("dsp.comp.enableLimiter")}</span>
          </label>
          <label className="dsp-limiter-slider-wrap">
            <span className="dsp-sub-label">{t("dsp.comp.ceiling")}</span>
            <input
              type="range"
              className="device-slider"
              min={-6}
              max={0}
              step={0.1}
              disabled={!draft.compressor.limiter_enabled}
              value={draft.compressor.limiter_ceiling_db}
              onChange={(e) =>
                onCommit((next) => {
                  next.compressor.limiter_ceiling_db = Number(e.target.value);
                })
              }
            />
            <span className="dsp-val">
              {draft.compressor.limiter_ceiling_db.toFixed(1)} dB
            </span>
          </label>
        </div>
      </section>
    </div>
  );
}
