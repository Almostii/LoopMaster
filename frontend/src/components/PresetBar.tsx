import { useEffect, useState } from "react";
import { useI18n } from "../i18n";
import type { PresetSummary } from "../types";

export function CreatePresetDialog({
  open,
  defaultFromCurrent = true,
  onClose,
  onSubmit,
}: {
  open: boolean;
  defaultFromCurrent?: boolean;
  onClose: () => void;
  onSubmit: (name: string, fromCurrent: boolean, activate: boolean) => void;
}) {
  const { t } = useI18n();
  const [name, setName] = useState("");
  const [fromCurrent, setFromCurrent] = useState(defaultFromCurrent);
  const [activate, setActivate] = useState(true);

  useEffect(() => {
    if (!open) return;
    setName("");
    setFromCurrent(defaultFromCurrent);
    setActivate(true);
  }, [open, defaultFromCurrent]);

  if (!open) return null;

  const trimmed = name.trim();
  const canSubmit = trimmed.length > 0 && trimmed.length <= 48;

  function handleFormSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (!canSubmit) return;
    onSubmit(trimmed, fromCurrent, activate);
    onClose();
  }

  return (
    <div className="modal-overlay" onClick={onClose}>
      <div className="modal-dialog" onClick={(e) => e.stopPropagation()}>
        <div className="modal-title">{t("preset.dialogTitle")}</div>
        <div className="modal-desc">{t("preset.dialogDesc")}</div>
        <form className="modal-form" onSubmit={handleFormSubmit}>
          <div className="modal-field">
            <label className="modal-label" htmlFor="preset-name-input">
              {t("preset.nameLabel")}
            </label>
            <input
              id="preset-name-input"
              type="text"
              autoFocus
              maxLength={48}
              placeholder={t("preset.namePlaceholder")}
              value={name}
              onChange={(e) => setName(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") onClose();
              }}
            />
          </div>

          <div className="modal-field">
            <span className="modal-label">{t("preset.initModeLabel")}</span>
            <div className="preset-mode-seg" role="group" aria-label={t("preset.initModeLabel")}>
              <button
                type="button"
                className={fromCurrent ? "is-active" : ""}
                aria-pressed={fromCurrent}
                onClick={() => setFromCurrent(true)}
              >
                {t("preset.copyCurrent")}
              </button>
              <button
                type="button"
                className={!fromCurrent ? "is-active" : ""}
                aria-pressed={!fromCurrent}
                onClick={() => setFromCurrent(false)}
              >
                {t("preset.createBlank")}
              </button>
            </div>
          </div>

          <label className="preset-activate-check">
            <input
              type="checkbox"
              checked={activate}
              onChange={(e) => setActivate(e.target.checked)}
            />
            <span>{t("preset.activateAfterCreate")}</span>
          </label>

          <div className="modal-actions">
            <button type="button" className="btn-secondary" onClick={onClose}>
              {t("common.cancel")}
            </button>
            <button type="submit" className="btn-primary" disabled={!canSubmit}>
              {t("preset.createSubmit")}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}

/** 主路由工作区顶部轻量预设快切条。 */
export default function PresetBar({
  presets,
  busy,
  onSwitch,
  onCreate,
  onManage,
}: {
  presets: PresetSummary[];
  busy: boolean;
  onSwitch: (presetId: string) => void;
  onCreate: (name: string, fromCurrent: boolean, activate: boolean) => void;
  onManage: () => void;
}) {
  const { t } = useI18n();
  const [createOpen, setCreateOpen] = useState(false);

  return (
    <>
      <div className="preset-bar" role="region" aria-label={t("preset.barAria")}>
        <div className="preset-bar-pills">
          {presets.map((preset) => (
            <button
              key={preset.id}
              type="button"
              className={`preset-pill ${preset.active ? "is-active" : ""}`}
              disabled={busy || preset.active}
              aria-pressed={preset.active}
              title={
                preset.active
                  ? t("preset.activeTooltip", { name: preset.name })
                  : t("preset.switchTooltip", {
                      name: preset.name,
                      sources: preset.source_count,
                      sends: preset.send_count,
                    })
              }
              onClick={() => onSwitch(preset.id)}
            >
              {preset.active && <span className="preset-pill-dot" aria-hidden="true" />}
              <span className="preset-pill-name">{preset.name}</span>
            </button>
          ))}
        </div>

        <div className="preset-bar-actions">
          <button
            type="button"
            className="preset-bar-btn"
            disabled={busy}
            onClick={() => setCreateOpen(true)}
            title={t("preset.newTitle")}
          >
            {t("preset.newBtn")}
          </button>
          <button
            type="button"
            className="preset-bar-btn"
            onClick={onManage}
            title={t("preset.manageTitle")}
          >
            {t("preset.manageBtn")}
          </button>
        </div>
      </div>

      <CreatePresetDialog
        open={createOpen}
        onClose={() => setCreateOpen(false)}
        onSubmit={onCreate}
      />
    </>
  );
}
