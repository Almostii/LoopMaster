import { useEffect, useMemo, useRef, useState } from "react";
import { useI18n, type MessageKey } from "../../i18n";
import {
  dbToRatio,
  EQ_MAX_DB,
  EQ_MIN_DB,
  evaluateEqBandDb,
  evaluateHpfDb,
  evaluateTotalResponseDb,
  formatFreq,
  freqToRatio,
  ratioToDb,
  ratioToFreq,
} from "../../lib/dspMath";
import type { EqBandKind, NodeDspConfig } from "../../types";
import {
  readCanvasTheme,
  subscribeTelemetry,
  syncCanvasSize,
  TELEMETRY_BINS,
  type DspTelemetryStore,
} from "./telemetry";

const BAND_KIND_KEY: Record<EqBandKind, MessageKey> = {
  low_shelf: "dsp.eq.kindLowShelf",
  peak: "dsp.eq.kindPeak",
  high_shelf: "dsp.eq.kindHighShelf",
};

const STAGE_H = 204;
const PAD_L = 36;
const PAD_R = 34;
const PAD_T = 14;
const PAD_B = 24;
const PLOT_H = STAGE_H - PAD_T - PAD_B;
const FREQ_TICKS = [20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000];
const DB_TICKS = [-18, -12, -6, 0, 6, 12, 18];
const SPEC_TICKS = [0, -24, -48, -72];
const CURVE_POINTS = 160;
const SPEC_FLOOR_DB = -72;

type SelectedSlot = "hpf" | number;

function formatTickFreq(hz: number): string {
  return hz >= 1000 ? `${hz / 1000}k` : `${hz}`;
}

function formatSignedDb(db: number): string {
  const fixed = db.toFixed(1);
  return db > 0.04 ? `+${fixed} dB` : `${fixed === "-0.0" ? "0.0" : fixed} dB`;
}

function dbToY(db: number): number {
  return PAD_T + dbToRatio(db) * PLOT_H;
}

function specDbToY(db: number): number {
  const ratio = Math.min(Math.max((0 - db) / (0 - SPEC_FLOOR_DB), 0), 1);
  return PAD_T + ratio * PLOT_H;
}

export default function EqWorkspace({
  draft,
  engineRunning,
  telemetryStore,
  onCommit,
  onFlattenEq,
  onDragStateChange,
}: {
  draft: NodeDspConfig;
  engineRunning: boolean;
  telemetryStore: DspTelemetryStore;
  onCommit: (
    updater: (next: NodeDspConfig) => void,
    options?: { immediate?: boolean; noticeText?: string },
  ) => void;
  onFlattenEq: () => void;
  onDragStateChange: (dragging: boolean) => void;
}) {
  const { t } = useI18n();
  const [selectedSlot, setSelectedSlot] = useState<SelectedSlot>(2);
  const [draggingSlot, setDraggingSlot] = useState<SelectedSlot | null>(null);
  const [stageWidth, setStageWidth] = useState(680);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const svgRef = useRef<SVGSVGElement | null>(null);

  const plotW = Math.max(100, stageWidth - PAD_L - PAD_R);
  const freqToX = (freqHz: number) => PAD_L + freqToRatio(freqHz) * plotW;

  useEffect(() => {
    onDragStateChange(draggingSlot !== null);
  }, [draggingSlot, onDragStateChange]);

  useEffect(() => () => onDragStateChange(false), [onDragStateChange]);

  // 监测舞台实际 CSS 宽度，确保 Canvas 与 SVG 等比 1:1 对齐、圆点不拉伸
  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const updateWidth = () => {
      const next = Math.max(320, Math.round(el.clientWidth));
      setStageWidth((prev) => (prev === next ? prev : next));
    };
    updateWidth();
    const ro = new ResizeObserver(updateWidth);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // 绘制底层 64 段实时前后频谱（零 React state 更新）
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;

    const draw = () => {
      const sized = syncCanvasSize(canvas);
      if (!sized) return;
      const { width, height, ctx } = sized;
      const theme = readCanvasTheme();
      const left = PAD_L;
      const right = Math.max(left + 10, width - PAD_R);
      const pw = right - left;
      const bottom = PAD_T + PLOT_H;

      ctx.clearRect(0, 0, width, height);

      // 右侧 dBFS 淡色刻度（不抢占左侧 EQ dB 增益主刻度）
      ctx.font = "9.5px system-ui, -apple-system, sans-serif";
      ctx.textAlign = "left";
      ctx.textBaseline = "middle";
      ctx.fillStyle = theme.textMuted;
      ctx.globalAlpha = 0.72;
      for (const db of SPEC_TICKS) {
        ctx.fillText(`${db}`, right + 5, specDbToY(db));
      }
      ctx.globalAlpha = 1;

      if (!telemetryStore.active) return;

      const drawTrace = (
        bins: Float32Array,
        strokeColor: string,
        fillStyle: string | CanvasGradient,
        lineWidth: number,
      ) => {
        const xs: number[] = new Array(TELEMETRY_BINS);
        const ys: number[] = new Array(TELEMETRY_BINS);
        for (let i = 0; i < TELEMETRY_BINS; i++) {
          xs[i] = left + (i / (TELEMETRY_BINS - 1)) * pw;
          ys[i] = specDbToY(bins[i]);
        }

        ctx.save();
        ctx.beginPath();
        ctx.rect(left, PAD_T, pw, PLOT_H);
        ctx.clip();

        ctx.beginPath();
        ctx.moveTo(xs[0], bottom);
        ctx.lineTo(xs[0], ys[0]);
        for (let i = 1; i < TELEMETRY_BINS - 1; i++) {
          const midX = (xs[i] + xs[i + 1]) * 0.5;
          const midY = (ys[i] + ys[i + 1]) * 0.5;
          ctx.quadraticCurveTo(xs[i], ys[i], midX, midY);
        }
        ctx.lineTo(xs[TELEMETRY_BINS - 1], ys[TELEMETRY_BINS - 1]);
        ctx.lineTo(xs[TELEMETRY_BINS - 1], bottom);
        ctx.closePath();
        ctx.fillStyle = fillStyle;
        ctx.fill();

        ctx.beginPath();
        ctx.moveTo(xs[0], ys[0]);
        for (let i = 1; i < TELEMETRY_BINS - 1; i++) {
          const midX = (xs[i] + xs[i + 1]) * 0.5;
          const midY = (ys[i] + ys[i + 1]) * 0.5;
          ctx.quadraticCurveTo(xs[i], ys[i], midX, midY);
        }
        ctx.lineTo(xs[TELEMETRY_BINS - 1], ys[TELEMETRY_BINS - 1]);
        ctx.strokeStyle = strokeColor;
        ctx.lineWidth = lineWidth;
        ctx.stroke();
        ctx.restore();
      };

      // 背层：处理前频谱（柔和中性灰）
      drawTrace(
        telemetryStore.spectrumPreDb,
        theme.isDark ? "rgba(180, 180, 188, 0.42)" : "rgba(110, 110, 115, 0.36)",
        theme.isDark ? "rgba(180, 180, 188, 0.12)" : "rgba(110, 110, 115, 0.1)",
        1.1,
      );

      // 前层：处理后频谱（湖青色渐变）
      const postGrad = ctx.createLinearGradient(0, PAD_T, 0, bottom);
      postGrad.addColorStop(0, `rgba(${theme.primaryRgb}, ${theme.isDark ? 0.3 : 0.24})`);
      postGrad.addColorStop(1, `rgba(${theme.primaryRgb}, 0.02)`);
      drawTrace(
        telemetryStore.spectrumPostDb,
        `rgba(${theme.primaryRgb}, ${theme.isDark ? 0.72 : 0.62})`,
        postGrad,
        1.35,
      );
    };

    draw();
    const unsub = subscribeTelemetry(telemetryStore, draw);
    const ro = new ResizeObserver(draw);
    ro.observe(canvas);
    return () => {
      unsub();
      ro.disconnect();
    };
  }, [telemetryStore, stageWidth]);

  const activeBandIdx = typeof selectedSlot === "number" ? selectedSlot : null;
  const activeBand = activeBandIdx !== null ? draft.eq.bands[activeBandIdx] : null;
  const eqModuleOn = draft.eq.enabled || draft.hpf.enabled;
  const isEqFlat = draft.eq.bands.every((b) => Math.abs(b.gain_db) < 0.05);

  // 计算 EQ 合成曲线、低切曲线与选中频段高亮曲线
  const paths = useMemo(() => {
    const totalPts: string[] = [];
    const hpfPts: string[] = [];
    const bandPts: string[] = [];
    const zeroY = dbToY(0);

    for (let i = 0; i <= CURVE_POINTS; i++) {
      const ratio = i / CURVE_POINTS;
      const freq = ratioToFreq(ratio);
      const x = PAD_L + ratio * plotW;
      const totalDb = evaluateTotalResponseDb(draft, freq);
      totalPts.push(`${i === 0 ? "M" : "L"}${x.toFixed(1)},${dbToY(totalDb).toFixed(1)}`);

      const hpfDb = evaluateHpfDb(draft.hpf, freq);
      hpfPts.push(`${i === 0 ? "M" : "L"}${x.toFixed(1)},${dbToY(hpfDb).toFixed(1)}`);

      const selDb =
        activeBand && draft.eq.enabled ? evaluateEqBandDb(activeBand, freq) : 0;
      bandPts.push(`${i === 0 ? "M" : "L"}${x.toFixed(1)},${dbToY(selDb).toFixed(1)}`);
    }

    const totalLine = totalPts.join(" ");
    const totalArea = `${totalLine} L${(PAD_L + plotW).toFixed(1)},${zeroY.toFixed(1)} L${PAD_L.toFixed(1)},${zeroY.toFixed(1)} Z`;
    return {
      totalLine,
      totalArea,
      hpfLine: hpfPts.join(" "),
      bandLine: bandPts.join(" "),
    };
  }, [draft, activeBand, plotW]);

  function pointerToCoords(
    clientX: number,
    clientY: number,
  ): { freq: number; gain: number } | null {
    const svg = svgRef.current;
    if (!svg) return null;
    const rect = svg.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;
    const sx = ((clientX - rect.left) / rect.width) * stageWidth;
    const sy = ((clientY - rect.top) / rect.height) * STAGE_H;
    const freqRatio = Math.min(Math.max((sx - PAD_L) / plotW, 0), 1);
    const dbRatio = Math.min(Math.max((sy - PAD_T) / PLOT_H, 0), 1);
    const freq = Math.round(ratioToFreq(freqRatio));
    const gain = Math.round(ratioToDb(dbRatio) * 2) / 2;
    return {
      freq: Math.min(Math.max(freq, 20), 20000),
      gain: Math.min(Math.max(gain, EQ_MIN_DB), EQ_MAX_DB),
    };
  }

  function handleHandlePointerDown(
    slot: SelectedSlot,
    e: React.PointerEvent<SVGCircleElement>,
  ) {
    e.preventDefault();
    e.stopPropagation();
    setSelectedSlot(slot);
    setDraggingSlot(slot);
    e.currentTarget.setPointerCapture(e.pointerId);
  }

  function handleHandlePointerMove(
    slot: SelectedSlot,
    e: React.PointerEvent<SVGCircleElement>,
  ) {
    if (draggingSlot !== slot) return;
    const coords = pointerToCoords(e.clientX, e.clientY);
    if (!coords) return;
    if (slot === "hpf") {
      onCommit((next) => {
        next.enabled = true;
        next.hpf.enabled = true;
        next.hpf.freq_hz = Math.min(Math.max(coords.freq, 20), 300);
      });
      return;
    }
    onCommit((next) => {
      next.enabled = true;
      next.eq.enabled = true;
      next.eq.bands[slot].enabled = true;
      next.eq.bands[slot].freq_hz = coords.freq;
      next.eq.bands[slot].gain_db = coords.gain;
    });
  }

  function handleHandlePointerUp(e: React.PointerEvent<SVGCircleElement>) {
    if (draggingSlot === null) return;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    setDraggingSlot(null);
  }

  function handleBandWheel(index: number, e: React.WheelEvent<SVGCircleElement>) {
    e.preventDefault();
    e.stopPropagation();
    setSelectedSlot(index);
    const delta = e.deltaY < 0 ? 0.15 : -0.15;
    onCommit((next) => {
      const q = next.eq.bands[index].q + delta;
      next.eq.bands[index].q =
        Math.round(Math.min(Math.max(q, 0.2), 12) * 100) / 100;
    });
  }

  return (
    <section className="dsp-module dsp-workspace-card">
      <div className="dsp-module-head">
        <div className="dsp-module-title-wrap">
          <span className="dsp-module-title">{t("dsp.eq.title")}</span>
          <span className="dsp-tag">0 ms</span>
          <span className="dsp-hint-inline">{t("dsp.eq.hint")}</span>
        </div>
        <div className="dsp-module-head-right">
          <button
            type="button"
            className="dsp-ghost-btn is-sm"
            disabled={isEqFlat}
            title={t("dsp.eq.resetTitle")}
            onClick={onFlattenEq}
          >
            {t("dsp.eq.resetBtn")}
          </button>
          <label className="switch switch-sm" title={t("dsp.eq.switchTitle")}>
            <input
              type="checkbox"
              checked={eqModuleOn}
              onChange={(e) =>
                onCommit(
                  (next) => {
                    if (e.target.checked) {
                      next.eq.enabled = true;
                      next.enabled = true;
                    } else {
                      next.eq.enabled = false;
                      next.hpf.enabled = false;
                    }
                  },
                  { immediate: true },
                )
              }
            />
            <span className="slider-round" />
          </label>
        </div>
      </div>

      {/* 双层实时频谱 + 交互曲线舞台 */}
      <div ref={stageRef} className="dsp-stage dsp-eq-stage">
        <canvas ref={canvasRef} className="dsp-eq-spectrum-canvas" />
        <svg
          ref={svgRef}
          className="dsp-eq-svg-overlay"
          viewBox={`0 0 ${stageWidth} ${STAGE_H}`}
        >
          {/* 纵向频率网格 */}
          {FREQ_TICKS.map((hz) => {
            const x = freqToX(hz);
            return (
              <g key={hz}>
                <line
                  x1={x}
                  y1={PAD_T}
                  x2={x}
                  y2={PAD_T + PLOT_H}
                  className="dsp-grid-line"
                />
                <text
                  x={x}
                  y={STAGE_H - 6}
                  textAnchor="middle"
                  className="dsp-axis-label"
                >
                  {formatTickFreq(hz)}
                </text>
              </g>
            );
          })}
          {/* 横向增益网格 */}
          {DB_TICKS.map((db) => {
            const y = dbToY(db);
            return (
              <g key={db}>
                <line
                  x1={PAD_L}
                  y1={y}
                  x2={PAD_L + plotW}
                  y2={y}
                  className={db === 0 ? "dsp-grid-zero" : "dsp-grid-line"}
                />
                {db % 6 === 0 && (
                  <text
                    x={PAD_L - 6}
                    y={y + 3}
                    textAnchor="end"
                    className="dsp-axis-label"
                  >
                    {db > 0 ? `+${db}` : db}
                  </text>
                )}
              </g>
            );
          })}

          {/* 响应面积与曲线 */}
          <path
            d={paths.totalArea}
            className={`dsp-eq-area ${eqModuleOn ? "is-on" : ""}`}
          />
          {draft.hpf.enabled && (
            <path d={paths.hpfLine} className="dsp-hpf-curve" />
          )}
          {draft.eq.enabled && activeBand?.enabled && (
            <path d={paths.bandLine} className="dsp-eq-band-curve" />
          )}
          <path
            d={paths.totalLine}
            className={`dsp-eq-total-curve ${eqModuleOn ? "is-on" : ""}`}
          />

          {/* 低切控制点（仅启用低切时展示） */}
          {draft.hpf.enabled && (() => {
            const cx = freqToX(draft.hpf.freq_hz);
            const cy = dbToY(-3);
            const isSel = selectedSlot === "hpf";
            return (
              <g key="hpf">
                <circle
                  cx={cx}
                  cy={cy}
                  r={isSel ? 9.5 : 8}
                  className={`dsp-eq-handle dsp-lc-handle ${isSel ? "is-selected" : ""}`}
                  onPointerDown={(e) => handleHandlePointerDown("hpf", e)}
                  onPointerMove={(e) => handleHandlePointerMove("hpf", e)}
                  onPointerUp={handleHandlePointerUp}
                  onPointerCancel={handleHandlePointerUp}
                  onDoubleClick={(e) => {
                    e.stopPropagation();
                    onCommit(
                      (next) => {
                        next.hpf.freq_hz = 80;
                      },
                      { immediate: true },
                    );
                  }}
                />
                <text
                  x={cx}
                  y={cy + 3}
                  textAnchor="middle"
                  className={`dsp-eq-handle-num dsp-lc-label ${isSel ? "is-selected" : ""}`}
                >
                  LC
                </text>
              </g>
            );
          })()}

          {/* 5 个可拖拽参数频段节点 */}
          {draft.eq.bands.map((band, index) => {
            const cx = freqToX(band.freq_hz);
            const cy = dbToY(band.gain_db);
            const isSel = selectedSlot === index;
            return (
              <g key={index}>
                <circle
                  cx={cx}
                  cy={cy}
                  r={isSel ? 9.5 : 7.5}
                  className={`dsp-eq-handle ${isSel ? "is-selected" : ""} ${band.enabled && draft.eq.enabled ? "" : "is-muted"}`}
                  onPointerDown={(e) => handleHandlePointerDown(index, e)}
                  onPointerMove={(e) => handleHandlePointerMove(index, e)}
                  onPointerUp={handleHandlePointerUp}
                  onPointerCancel={handleHandlePointerUp}
                  onWheel={(e) => handleBandWheel(index, e)}
                  onDoubleClick={(e) => {
                    e.stopPropagation();
                    onCommit(
                      (next) => {
                        next.eq.bands[index].gain_db = 0;
                      },
                      { immediate: true },
                    );
                  }}
                />
                <text
                  x={cx}
                  y={cy + 3.5}
                  textAnchor="middle"
                  className={`dsp-eq-handle-num ${isSel ? "is-selected" : ""}`}
                >
                  {index + 1}
                </text>
              </g>
            );
          })}
        </svg>

        {/* 轻量图例与离线提示 */}
        <div className="dsp-stage-hud">
          {engineRunning ? (
            <div className="dsp-legend">
              <span className="dsp-legend-item">
                <i className="dsp-swatch is-pre" />
                <span>{t("dsp.eq.legendPre")}</span>
              </span>
              <span className="dsp-legend-item">
                <i className="dsp-swatch is-post" />
                <span>{t("dsp.eq.legendPost")}</span>
              </span>
            </div>
          ) : (
            <span className="dsp-offline-pill">{t("dsp.eq.offline")}</span>
          )}
        </div>
      </div>

      {/* 6 槽位频段切换条（LC 低切 + B1..B5） */}
      <div className="dsp-band-strip-6">
        <button
          type="button"
          className={`dsp-band-pill dsp-lc-pill ${selectedSlot === "hpf" ? "is-selected" : ""} ${draft.hpf.enabled ? "" : "is-off"}`}
          onClick={() => setSelectedSlot("hpf")}
        >
          <span className="dsp-band-pill-id">LC</span>
          <span>{t("dsp.eq.lowCutShort")}</span>
          <span className="dsp-band-pill-db">
            {draft.hpf.enabled
              ? `${Math.round(draft.hpf.freq_hz)}Hz`
              : t("dsp.eq.off")}
          </span>
        </button>
        {draft.eq.bands.map((band, index) => (
          <button
            key={index}
            type="button"
            className={`dsp-band-pill ${selectedSlot === index ? "is-selected" : ""} ${band.enabled && draft.eq.enabled ? "" : "is-off"}`}
            onClick={() => setSelectedSlot(index)}
          >
            <span className="dsp-band-pill-id">B{index + 1}</span>
            <span>{formatFreq(band.freq_hz)}</span>
            <span className="dsp-band-pill-db">
              {band.gain_db > 0.04 ? "+" : ""}
              {band.gain_db.toFixed(1)}
            </span>
          </button>
        ))}
      </div>

      {/* 底部选中项精细参数 */}
      <div className="dsp-band-detail">
        {selectedSlot === "hpf" ? (
          <>
            <div className="dsp-band-detail-top">
              <label className="dsp-inline-check">
                <input
                  type="checkbox"
                  checked={draft.hpf.enabled}
                  onChange={(e) =>
                    onCommit(
                      (next) => {
                        next.hpf.enabled = e.target.checked;
                        if (e.target.checked) next.enabled = true;
                      },
                      { immediate: true },
                    )
                  }
                />
                <span>{t("dsp.eq.enableHpf")}</span>
              </label>
              <div className="dsp-segmented">
                {([12, 24] as const).map((slope) => (
                  <button
                    key={slope}
                    type="button"
                    className={`dsp-seg-btn ${draft.hpf.slope_db === slope ? "is-active" : ""}`}
                    onClick={() =>
                      onCommit(
                        (next) => {
                          next.hpf.slope_db = slope;
                        },
                        { immediate: true },
                      )
                    }
                  >
                    {slope} dB/oct
                  </button>
                ))}
              </div>
            </div>
            <div className="dsp-hpf-controls">
              <label className="dsp-slider-field">
                <span className="dsp-slider-meta">
                  <span>{t("dsp.eq.cutoff")}</span>
                  <span className="dsp-val">{Math.round(draft.hpf.freq_hz)} Hz</span>
                </span>
                <input
                  type="range"
                  className="device-slider"
                  min={20}
                  max={300}
                  step={1}
                  value={draft.hpf.freq_hz}
                  onChange={(e) =>
                    onCommit((next) => {
                      next.hpf.freq_hz = Number(e.target.value);
                    })
                  }
                />
              </label>
              <p className="dsp-inline-note">{t("dsp.eq.hpfNote")}</p>
            </div>
          </>
        ) : activeBand !== null && activeBandIdx !== null ? (
          <>
            <div className="dsp-band-detail-top">
              <label className="dsp-inline-check">
                <input
                  type="checkbox"
                  checked={activeBand.enabled}
                  onChange={(e) =>
                    onCommit(
                      (next) => {
                        next.eq.bands[activeBandIdx].enabled = e.target.checked;
                      },
                      { immediate: true },
                    )
                  }
                />
                <span>{t("dsp.eq.band", { index: activeBandIdx + 1 })}</span>
              </label>
              <div className="dsp-segmented">
                {(["low_shelf", "peak", "high_shelf"] as EqBandKind[]).map(
                  (kind) => (
                    <button
                      key={kind}
                      type="button"
                      className={`dsp-seg-btn ${activeBand.kind === kind ? "is-active" : ""}`}
                      onClick={() =>
                        onCommit(
                          (next) => {
                            next.eq.bands[activeBandIdx].kind = kind;
                          },
                          { immediate: true },
                        )
                      }
                    >
                      {t(BAND_KIND_KEY[kind])}
                    </button>
                  ),
                )}
              </div>
            </div>
            <div className="dsp-param-grid-3">
              <label className="dsp-slider-field">
                <span className="dsp-slider-meta">
                  <span>{t("dsp.eq.freq")}</span>
                  <span className="dsp-val">{formatFreq(activeBand.freq_hz)}</span>
                </span>
                <input
                  type="range"
                  className="device-slider"
                  min={0}
                  max={1000}
                  step={1}
                  value={Math.round(freqToRatio(activeBand.freq_hz) * 1000)}
                  onChange={(e) =>
                    onCommit((next) => {
                      next.eq.bands[activeBandIdx].freq_hz = Math.round(
                        ratioToFreq(Number(e.target.value) / 1000),
                      );
                    })
                  }
                />
              </label>
              <label className="dsp-slider-field">
                <span className="dsp-slider-meta">
                  <span>{t("dsp.eq.gain")}</span>
                  <span className="dsp-val">
                    {formatSignedDb(activeBand.gain_db)}
                  </span>
                </span>
                <input
                  type="range"
                  className="device-slider"
                  min={EQ_MIN_DB}
                  max={EQ_MAX_DB}
                  step={0.5}
                  value={activeBand.gain_db}
                  onChange={(e) =>
                    onCommit((next) => {
                      next.eq.bands[activeBandIdx].gain_db = Number(e.target.value);
                    })
                  }
                />
              </label>
              <label className="dsp-slider-field">
                <span className="dsp-slider-meta">
                  <span>{t("dsp.eq.q")}</span>
                  <span className="dsp-val">{activeBand.q.toFixed(2)}</span>
                </span>
                <input
                  type="range"
                  className="device-slider"
                  min={0.2}
                  max={12}
                  step={0.05}
                  value={activeBand.q}
                  onChange={(e) =>
                    onCommit((next) => {
                      next.eq.bands[activeBandIdx].q = Number(e.target.value);
                    })
                  }
                />
              </label>
            </div>
          </>
        ) : null}
      </div>
    </section>
  );
}
