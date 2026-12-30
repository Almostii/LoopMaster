import { useEffect, useRef, useState } from "react";
import { useI18n } from "../../i18n";
import { dbToPerceptual, linToDb, perceptualAmp } from "../../lib/dspMath";
import type { NodeDspConfig } from "../../types";
import {
  readCanvasTheme,
  subscribeTelemetry,
  syncCanvasSize,
  TELEMETRY_HISTORY_MAX,
  type DspTelemetryStore,
} from "./telemetry";

const FLOOR_DB = -72;
const PAD_L = 36;
const PAD_R = 14;
const PAD_T = 30;
const PAD_B = 14;
const DB_GUIDE_TICKS = [-12, -30, -48, -60];

interface HudStats {
  reductionDb: number;
  vadProb: number;
  gateOpen: boolean;
}

export default function DenoiseWorkspace({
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
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const draftRef = useRef(draft);
  draftRef.current = draft;
  const draggingGateRef = useRef(false);
  const [draggingGate, setDraggingGate] = useState(false);
  const [hud, setHud] = useState<HudStats>({
    reductionDb: 0,
    vadProb: -1,
    gateOpen: true,
  });
  const smoothReductionRef = useRef(0);
  const lastHudTsRef = useRef(0);

  useEffect(() => {
    onDragStateChange(draggingGate);
  }, [draggingGate, onDragStateChange]);

  useEffect(() => () => onDragStateChange(false), [onDragStateChange]);

  // 绘制 2.2 秒双轨感知对数对比波形（零 React 主树重绘）
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;

    const draw = () => {
      const sized = syncCanvasSize(canvas);
      if (!sized) return;
      const { width, height, ctx } = sized;
      const theme = readCanvasTheme();
      const cfg = draftRef.current;
      const plotW = Math.max(40, width - PAD_L - PAD_R);
      const plotH = Math.max(40, height - PAD_T - PAD_B);
      const midY = PAD_T + plotH * 0.5;
      const halfH = plotH * 0.5;

      ctx.clearRect(0, 0, width, height);

      // 水平参考线（dBFS 感知刻度，上下对称）
      ctx.font = "9.5px system-ui, -apple-system, sans-serif";
      ctx.textAlign = "right";
      ctx.textBaseline = "middle";

      for (const db of DB_GUIDE_TICKS) {
        const amp = dbToPerceptual(db, FLOOR_DB);
        const dy = amp * halfH;
        ctx.strokeStyle = theme.border;
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.moveTo(PAD_L, midY - dy);
        ctx.lineTo(PAD_L + plotW, midY - dy);
        ctx.moveTo(PAD_L, midY + dy);
        ctx.lineTo(PAD_L + plotW, midY + dy);
        ctx.stroke();

        ctx.fillStyle = theme.textMuted;
        ctx.fillText(`${db}`, PAD_L - 6, midY - dy);
      }

      // 中心零线
      ctx.strokeStyle = theme.isDark
        ? "rgba(255,255,255,0.14)"
        : "rgba(0,0,0,0.12)";
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.moveTo(PAD_L, midY);
      ctx.lineTo(PAD_L + plotW, midY);
      ctx.stroke();

      const history = telemetryStore.history;
      if (telemetryStore.active && history.length > 0) {
        const n = history.length;
        const stepX = plotW / (TELEMETRY_HISTORY_MAX - 1);
        const startX = PAD_L + (TELEMETRY_HISTORY_MAX - n) * stepX;

        const drawEnvelope = (
          getVal: (idx: number) => number,
          fillStyle: string,
          strokeStyle: string | null,
        ) => {
          ctx.beginPath();
          for (let i = 0; i < n; i++) {
            const x = startX + i * stepX;
            const y = midY - perceptualAmp(getVal(i), FLOOR_DB) * halfH;
            if (i === 0) ctx.moveTo(x, y);
            else ctx.lineTo(x, y);
          }
          for (let i = n - 1; i >= 0; i--) {
            const x = startX + i * stepX;
            const y = midY + perceptualAmp(getVal(i), FLOOR_DB) * halfH;
            ctx.lineTo(x, y);
          }
          ctx.closePath();
          ctx.fillStyle = fillStyle;
          ctx.fill();
          if (strokeStyle) {
            ctx.strokeStyle = strokeStyle;
            ctx.lineWidth = 1;
            ctx.stroke();
          }
        };

        // 背层：降噪/门限前灰影波形（峰值轮廓 + RMS 内核）
        drawEnvelope(
          (i) => history[i].pre_denoise_peak,
          theme.isDark ? "rgba(180, 180, 188, 0.2)" : "rgba(110, 110, 115, 0.16)",
          theme.isDark ? "rgba(180, 180, 188, 0.34)" : "rgba(110, 110, 115, 0.28)",
        );
        drawEnvelope(
          (i) => history[i].pre_denoise_rms,
          theme.isDark ? "rgba(180, 180, 188, 0.24)" : "rgba(110, 110, 115, 0.2)",
          null,
        );

        // 前层：降噪/门限后湖青色波形（峰值轮廓 + RMS 内核）
        drawEnvelope(
          (i) => history[i].post_denoise_peak,
          `rgba(${theme.primaryRgb}, ${theme.isDark ? 0.32 : 0.24})`,
          `rgba(${theme.primaryRgb}, ${theme.isDark ? 0.78 : 0.68})`,
        );
        drawEnvelope(
          (i) => history[i].post_denoise_rms,
          `rgba(${theme.primaryRgb}, ${theme.isDark ? 0.52 : 0.42})`,
          null,
        );

        // 低频节流刷新顶部状态 HUD（~10 Hz）
        const now = performance.now();
        if (now - lastHudTsRef.current > 100) {
          lastHudTsRef.current = now;
          const latest = history[n - 1];
          const preDb = linToDb(latest.pre_denoise_rms, FLOOR_DB);
          const postDb = linToDb(latest.post_denoise_rms, FLOOR_DB);
          const delta = Math.min(0, postDb - preDb);
          smoothReductionRef.current += (delta - smoothReductionRef.current) * 0.45;
          setHud({
            reductionDb: smoothReductionRef.current,
            vadProb: latest.vad_prob,
            gateOpen: latest.gate_open,
          });
        }
      }

      // 噪声门阈值线（可上下拖拽调整）
      if (cfg.gate.enabled) {
        const amp = dbToPerceptual(cfg.gate.threshold_db, FLOOR_DB);
        const dy = amp * halfH;
        const gateColor = `rgba(${theme.warnRgb}, ${theme.isDark ? 0.85 : 0.78})`;

        ctx.save();
        ctx.strokeStyle = gateColor;
        ctx.lineWidth = 1.3;
        ctx.setLineDash([5, 4]);
        ctx.beginPath();
        ctx.moveTo(PAD_L, midY - dy);
        ctx.lineTo(PAD_L + plotW, midY - dy);
        ctx.moveTo(PAD_L, midY + dy);
        ctx.lineTo(PAD_L + plotW, midY + dy);
        ctx.stroke();
        ctx.restore();

        // 拖拽握把标签
        const label = t("dsp.denoise.gateTag", {
          db: Math.round(cfg.gate.threshold_db),
        });
        ctx.font = "600 10px system-ui, -apple-system, sans-serif";
        const tw = ctx.measureText(label).width;
        const px = PAD_L + 6;
        const py = Math.max(PAD_T + 2, midY - dy - 18);
        ctx.fillStyle = theme.cardBg;
        ctx.strokeStyle = gateColor;
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.roundRect(px, py, tw + 12, 16, 4);
        ctx.fill();
        ctx.stroke();
        ctx.fillStyle = theme.isDark ? "#fbbf24" : "#b45309";
        ctx.textAlign = "left";
        ctx.textBaseline = "middle";
        ctx.fillText(label, px + 6, py + 8);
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
  }, [telemetryStore, draft.gate.enabled, draft.gate.threshold_db, t]);

  function pointerToGateDb(clientY: number): number | null {
    const canvas = canvasRef.current;
    if (!canvas) return null;
    const rect = canvas.getBoundingClientRect();
    if (rect.height <= 0) return null;
    const plotH = Math.max(40, rect.height - PAD_T - PAD_B);
    const midY = PAD_T + plotH * 0.5;
    const distRatio = Math.min(
      Math.max(Math.abs(clientY - rect.top - midY) / (plotH * 0.5), 0),
      1,
    );
    const db = Math.round(FLOOR_DB + distRatio * -FLOOR_DB);
    return Math.min(Math.max(db, -80), 0);
  }

  function handlePointerDown(e: React.PointerEvent<HTMLCanvasElement>) {
    if (!draft.gate.enabled) return;
    e.preventDefault();
    draggingGateRef.current = true;
    setDraggingGate(true);
    e.currentTarget.setPointerCapture(e.pointerId);
    const nextDb = pointerToGateDb(e.clientY);
    if (nextDb !== null) {
      onCommit((next) => {
        next.enabled = true;
        next.gate.threshold_db = nextDb;
      });
    }
  }

  function handlePointerMove(e: React.PointerEvent<HTMLCanvasElement>) {
    if (!draggingGateRef.current) return;
    const nextDb = pointerToGateDb(e.clientY);
    if (nextDb !== null) {
      onCommit((next) => {
        next.gate.threshold_db = nextDb;
      });
    }
  }

  function handlePointerUp(e: React.PointerEvent<HTMLCanvasElement>) {
    if (!draggingGateRef.current) return;
    draggingGateRef.current = false;
    setDraggingGate(false);
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
  }

  const showReduction = engineRunning && hud.reductionDb < -0.8;

  return (
    <div className="dsp-workspace-stack">
      {/* 实时双轨滚动对比波形舞台 */}
      <div className="dsp-stage dsp-wave-stage">
        <canvas
          ref={canvasRef}
          className={`dsp-wave-canvas ${draft.gate.enabled ? "is-gate-draggable" : ""}`}
          onPointerDown={handlePointerDown}
          onPointerMove={handlePointerMove}
          onPointerUp={handlePointerUp}
          onPointerCancel={handlePointerUp}
        />
        <div className="dsp-stage-hud is-spread">
          <div className="dsp-legend">
            <span className="dsp-legend-item">
              <i className="dsp-swatch is-pre" />
              <span>{t("dsp.denoise.legendPre")}</span>
            </span>
            <span className="dsp-legend-item">
              <i className="dsp-swatch is-post" />
              <span>{t("dsp.denoise.legendPost")}</span>
            </span>
            {draft.gate.enabled && (
              <span className="dsp-hint-inline">
                {t("dsp.denoise.dragGateHint")}
              </span>
            )}
          </div>
          <div className="dsp-hud-pills">
            {!engineRunning ? (
              <span className="dsp-offline-pill">
                {t("dsp.denoise.offline")}
              </span>
            ) : (
              <>
                {showReduction && (
                  <span className="dsp-status-chip is-accent">
                    {t("dsp.denoise.reduction", {
                      db: hud.reductionDb.toFixed(1),
                    })}
                  </span>
                )}
                {draft.denoise.enabled && hud.vadProb >= 0 && (
                  <span
                    className={`dsp-status-chip ${hud.vadProb >= 0.45 ? "is-speech" : ""}`}
                  >
                    <i className="dsp-led" />
                    {hud.vadProb >= 0.45
                      ? t("dsp.denoise.speech")
                      : t("dsp.denoise.suppressing")}
                  </span>
                )}
                {draft.gate.enabled && (
                  <span
                    className={`dsp-status-chip ${hud.gateOpen ? "is-open" : "is-closed"}`}
                  >
                    <i className="dsp-led" />
                    {hud.gateOpen
                      ? t("dsp.denoise.gateOpen")
                      : t("dsp.denoise.gateClosed")}
                  </span>
                )}
              </>
            )}
          </div>
        </div>
      </div>

      {/* 底部并排紧凑控制卡 */}
      <div className="dsp-module-grid">
        <section className={`dsp-module ${draft.denoise.enabled ? "is-latency-warn" : ""}`}>
          <div className="dsp-module-head">
            <div className="dsp-module-title-wrap">
              <span className="dsp-module-title">
                {t("dsp.denoise.rnnoiseTitle")}
              </span>
              <span className="dsp-tag is-warn">+10 ms</span>
            </div>
            <label className="switch switch-sm">
              <input
                type="checkbox"
                checked={draft.denoise.enabled}
                onChange={(e) =>
                  onCommit(
                    (next) => {
                      next.denoise.enabled = e.target.checked;
                      if (e.target.checked) next.enabled = true;
                    },
                    { immediate: true },
                  )
                }
              />
              <span className="slider-round" />
            </label>
          </div>
          <p className="dsp-module-desc">{t("dsp.denoise.rnnoiseDesc")}</p>
          <label className="dsp-slider-field">
            <span className="dsp-slider-meta">
              <span>{t("dsp.denoise.strength")}</span>
              <span className="dsp-val">
                {Math.round(draft.denoise.strength * 100)}%
              </span>
            </span>
            <input
              type="range"
              className="device-slider"
              min={0}
              max={100}
              step={1}
              value={Math.round(draft.denoise.strength * 100)}
              onChange={(e) =>
                onCommit((next) => {
                  next.denoise.strength = Number(e.target.value) / 100;
                })
              }
            />
          </label>
        </section>

        <section className="dsp-module">
          <div className="dsp-module-head">
            <div className="dsp-module-title-wrap">
              <span className="dsp-module-title">
                {t("dsp.denoise.gateTitle")}
              </span>
              <span className="dsp-tag">0 ms</span>
            </div>
            <label className="switch switch-sm">
              <input
                type="checkbox"
                checked={draft.gate.enabled}
                onChange={(e) =>
                  onCommit(
                    (next) => {
                      next.gate.enabled = e.target.checked;
                      if (e.target.checked) next.enabled = true;
                    },
                    { immediate: true },
                  )
                }
              />
              <span className="slider-round" />
            </label>
          </div>
          <div className="dsp-param-grid-2">
            <label className="dsp-slider-field">
              <span className="dsp-slider-meta">
                <span>{t("dsp.denoise.threshold")}</span>
                <span className="dsp-val">
                  {draft.gate.threshold_db.toFixed(0)} dB
                </span>
              </span>
              <input
                type="range"
                className="device-slider"
                min={-80}
                max={0}
                step={1}
                value={draft.gate.threshold_db}
                onChange={(e) =>
                  onCommit((next) => {
                    next.gate.threshold_db = Number(e.target.value);
                  })
                }
              />
            </label>
            <label className="dsp-slider-field">
              <span className="dsp-slider-meta">
                <span>{t("dsp.denoise.range")}</span>
                <span className="dsp-val">
                  {draft.gate.range_db.toFixed(0)} dB
                </span>
              </span>
              <input
                type="range"
                className="device-slider"
                min={-80}
                max={0}
                step={1}
                value={draft.gate.range_db}
                onChange={(e) =>
                  onCommit((next) => {
                    next.gate.range_db = Number(e.target.value);
                  })
                }
              />
            </label>
            <label className="dsp-slider-field">
              <span className="dsp-slider-meta">
                <span>{t("dsp.denoise.hold")}</span>
                <span className="dsp-val">
                  {Math.round(draft.gate.hold_ms)} ms
                </span>
              </span>
              <input
                type="range"
                className="device-slider"
                min={0}
                max={500}
                step={5}
                value={draft.gate.hold_ms}
                onChange={(e) =>
                  onCommit((next) => {
                    next.gate.hold_ms = Number(e.target.value);
                  })
                }
              />
            </label>
            <label className="dsp-slider-field">
              <span className="dsp-slider-meta">
                <span>{t("dsp.denoise.release")}</span>
                <span className="dsp-val">
                  {Math.round(draft.gate.release_ms)} ms
                </span>
              </span>
              <input
                type="range"
                className="device-slider"
                min={10}
                max={1000}
                step={5}
                value={draft.gate.release_ms}
                onChange={(e) =>
                  onCommit((next) => {
                    next.gate.release_ms = Number(e.target.value);
                  })
                }
              />
            </label>
          </div>
        </section>
      </div>
    </div>
  );
}
