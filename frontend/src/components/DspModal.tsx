import { useCallback, useEffect, useRef, useState } from "react";
import { pollDspTelemetry, setDspProbe } from "../api";
import { useI18n, type MessageKey } from "../i18n";
import {
  cloneNodeDsp,
  createDefaultNodeDsp,
  dspAddedLatencyMs,
  DSP_TEMPLATES,
  flattenEq,
  normalizeNodeDsp,
} from "../lib/dspMath";
import type { DspNodeTarget, NodeDspConfig } from "../types";
import CompressorWorkspace from "./dsp/CompressorWorkspace";
import DenoiseWorkspace from "./dsp/DenoiseWorkspace";
import EqWorkspace from "./dsp/EqWorkspace";
import {
  applyTelemetrySnapshot,
  createTelemetryStore,
  resetTelemetryStore,
} from "./dsp/telemetry";

const TARGET_BADGE_KEY: Record<DspNodeTarget, MessageKey> = {
  source: "dsp.targetSource",
  bus: "dsp.targetBus",
  sink: "dsp.targetSink",
};

type DspTab = "denoise" | "eq" | "comp";

export default function DspModal({
  target,
  nodeId,
  nodeName,
  engineRunning,
  config,
  onChange,
  onClose,
}: {
  target: DspNodeTarget;
  nodeId: string;
  nodeName: string;
  engineRunning: boolean;
  config?: NodeDspConfig;
  onChange: (
    next: NodeDspConfig,
    options?: { immediate?: boolean; noticeText?: string },
  ) => void;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const [draft, setDraft] = useState<NodeDspConfig>(() =>
    normalizeNodeDsp(config),
  );
  const [activeTab, setActiveTab] = useState<DspTab>("denoise");
  const [templatesOpen, setTemplatesOpen] = useState(false);
  const [isDragging, setIsDragging] = useState(false);

  const telemetryStoreRef = useRef(createTelemetryStore());
  const telemetryStore = telemetryStoreRef.current;
  const lastLocalEditRef = useRef<number>(0);
  const prevKeyRef = useRef<string>(`${target}:${nodeId}`);

  // 切换目标节点时立即同步；同一节点拖动期间 400ms 内忽略外部 revision 回推，避免滑块抖动。
  useEffect(() => {
    const key = `${target}:${nodeId}`;
    if (prevKeyRef.current !== key) {
      prevKeyRef.current = key;
      lastLocalEditRef.current = 0;
      setTemplatesOpen(false);
      setDraft(normalizeNodeDsp(config));
      return;
    }
    if (isDragging) return;
    if (Date.now() - lastLocalEditRef.current < 400) return;
    setDraft(normalizeNodeDsp(config));
  }, [target, nodeId, config, isDragging]);

  // 弹窗打开期间锁定单节点探针并执行非重叠 ~30 Hz 遥测轮询；关闭即释放探针。
  useEffect(() => {
    let cancelled = false;
    let timer: number | null = null;
    resetTelemetryStore(telemetryStore);
    void setDspProbe(target, nodeId).catch(() => {});

    const tick = async () => {
      if (cancelled) return;
      try {
        const snap = await pollDspTelemetry();
        if (!cancelled) {
          applyTelemetrySnapshot(telemetryStore, snap);
        }
      } catch {
        // 引擎启停或重载瞬间忽略单帧失败
      }
      if (!cancelled) {
        timer = window.setTimeout(() => {
          void tick();
        }, 33);
      }
    };

    void tick();
    return () => {
      cancelled = true;
      if (timer !== null) window.clearTimeout(timer);
      void setDspProbe(null).catch(() => {});
    };
  }, [target, nodeId, engineRunning, telemetryStore]);

  // Esc 优先收起模板抽屉，其次关闭弹窗
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        if (templatesOpen) {
          setTemplatesOpen(false);
        } else {
          onClose();
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [templatesOpen, onClose]);

  const commit = useCallback(
    (
      updater: (next: NodeDspConfig) => void,
      options?: { immediate?: boolean; noticeText?: string },
    ) => {
      lastLocalEditRef.current = Date.now();
      setDraft((prev) => {
        const next = cloneNodeDsp(prev);
        updater(next);
        onChange(next, options);
        return next;
      });
    },
    [onChange],
  );

  const applyDirect = useCallback(
    (
      next: NodeDspConfig,
      options?: { immediate?: boolean; noticeText?: string },
    ) => {
      lastLocalEditRef.current = Date.now();
      setDraft(next);
      onChange(next, options);
    },
    [onChange],
  );

  const handleFlattenEq = useCallback(() => {
    applyDirect(flattenEq(draft), { immediate: true });
  }, [applyDirect, draft]);

  const latencyMs = dspAddedLatencyMs(draft);
  const eqActive = draft.enabled && (draft.eq.enabled || draft.hpf.enabled);
  const denoiseActive =
    draft.enabled && (draft.denoise.enabled || draft.gate.enabled);
  const compActive = draft.enabled && draft.compressor.enabled;

  return (
    <div className="modal-overlay dsp-modal-overlay" onClick={onClose}>
      <div
        className="modal-dialog dsp-modal"
        role="dialog"
        aria-modal="true"
        aria-label={t("dsp.dialogAria", { name: nodeName })}
        onClick={(e) => e.stopPropagation()}
      >
        {/* 顶栏 */}
        <header className="dsp-header">
          <div className="dsp-title-group">
            <span className="dsp-target-badge">{t(TARGET_BADGE_KEY[target])}</span>
            <h3 className="dsp-title" title={nodeName}>
              {nodeName}
            </h3>
            <span
              className={`dsp-latency-pill ${latencyMs > 0 ? "has-latency" : ""}`}
            >
              {latencyMs > 0
                ? t("dsp.latencyDenoise", { ms: latencyMs })
                : t("dsp.latencyZero")}
            </span>
          </div>
          <div className="dsp-header-actions">
            <button
              type="button"
              className={`dsp-ghost-btn dsp-tpl-trigger ${templatesOpen ? "is-open" : ""}`}
              aria-expanded={templatesOpen}
              onClick={() => setTemplatesOpen((v) => !v)}
            >
              <span>{t("dsp.templates")}</span>
              <span className="dsp-caret" aria-hidden="true">
                {templatesOpen ? "▴" : "▾"}
              </span>
            </button>
            <label className="dsp-master-toggle" title={t("dsp.masterToggleTitle")}>
              <span className="dsp-master-label">
                {draft.enabled ? t("common.enabled") : t("common.bypassed")}
              </span>
              <span className="switch switch-sm">
                <input
                  type="checkbox"
                  checked={draft.enabled}
                  onChange={(e) =>
                    commit(
                      (next) => {
                        next.enabled = e.target.checked;
                      },
                      { immediate: true },
                    )
                  }
                />
                <span className="slider-round" />
              </span>
            </label>
            <button
              type="button"
              className="dsp-ghost-btn"
              onClick={() => {
                setTemplatesOpen(false);
                applyDirect(createDefaultNodeDsp(), {
                  immediate: true,
                  noticeText: t("dsp.resetNotice", { name: nodeName }),
                });
              }}
            >
              {t("common.reset")}
            </button>
            <button
              type="button"
              className="dsp-close-btn"
              aria-label={t("dsp.closeAria")}
              onClick={onClose}
            >
              ×
            </button>
          </div>
        </header>

        {/* 可折叠快捷模板抽屉（默认收起） */}
        {templatesOpen && (
          <div className="dsp-templates-drawer">
            <div className="dsp-templates-grid">
              {DSP_TEMPLATES.map((tpl) => {
                const tplLabel = t(`dsp.tpl.${tpl.id}.label` as MessageKey);
                const tplDesc = t(`dsp.tpl.${tpl.id}.desc` as MessageKey);
                return (
                  <button
                    key={tpl.id}
                    type="button"
                    className="dsp-tpl-card"
                    onClick={() => {
                      setTemplatesOpen(false);
                      applyDirect(tpl.build(), {
                        immediate: true,
                        noticeText: t("dsp.appliedTpl", { name: tplLabel }),
                      });
                    }}
                  >
                    <span className="dsp-tpl-card-head">
                      <span className="dsp-tpl-card-title">{tplLabel}</span>
                      {tpl.latencyMs > 0 && (
                        <span className="dsp-tpl-latency">+{tpl.latencyMs}ms</span>
                      )}
                    </span>
                    <span className="dsp-tpl-card-desc">{tplDesc}</span>
                  </button>
                );
              })}
            </div>
          </div>
        )}

        {/* 三模块切换栏（信号流顺序） */}
        <nav className="dsp-tabs-bar" aria-label={t("dsp.tabsAria")}>
          <div className="dsp-tabs-track" role="tablist">
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "denoise"}
              className={`dsp-tab-btn ${activeTab === "denoise" ? "is-active" : ""}`}
              onClick={() => setActiveTab("denoise")}
            >
              <span className={`dsp-tab-dot ${denoiseActive ? "is-on" : ""}`} />
              <span>{t("dsp.tabDenoise")}</span>
              {draft.denoise.enabled && (
                <span className="dsp-tab-chip is-warn">+10ms</span>
              )}
            </button>
            <span className="dsp-flow-arrow" aria-hidden="true">
              ›
            </span>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "eq"}
              className={`dsp-tab-btn ${activeTab === "eq" ? "is-active" : ""}`}
              onClick={() => setActiveTab("eq")}
            >
              <span className={`dsp-tab-dot ${eqActive ? "is-on" : ""}`} />
              <span>{t("dsp.tabEq")}</span>
              {draft.hpf.enabled && draft.enabled && (
                <span className="dsp-tab-chip">LC</span>
              )}
            </button>
            <span className="dsp-flow-arrow" aria-hidden="true">
              ›
            </span>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "comp"}
              className={`dsp-tab-btn ${activeTab === "comp" ? "is-active" : ""}`}
              onClick={() => setActiveTab("comp")}
            >
              <span className={`dsp-tab-dot ${compActive ? "is-on" : ""}`} />
              <span>{t("dsp.tabComp")}</span>
            </button>
          </div>
        </nav>

        {/* 当前模块工作台 */}
        <div className={`dsp-body ${draft.enabled ? "" : "is-bypassed"}`}>
          {activeTab === "eq" && (
            <EqWorkspace
              draft={draft}
              engineRunning={engineRunning}
              telemetryStore={telemetryStore}
              onCommit={commit}
              onFlattenEq={handleFlattenEq}
              onDragStateChange={setIsDragging}
            />
          )}
          {activeTab === "denoise" && (
            <DenoiseWorkspace
              draft={draft}
              engineRunning={engineRunning}
              telemetryStore={telemetryStore}
              onCommit={commit}
              onDragStateChange={setIsDragging}
            />
          )}
          {activeTab === "comp" && (
            <CompressorWorkspace
              draft={draft}
              engineRunning={engineRunning}
              telemetryStore={telemetryStore}
              onCommit={commit}
              onDragStateChange={setIsDragging}
            />
          )}
        </div>
      </div>
    </div>
  );
}
