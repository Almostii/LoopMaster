import { useState } from "react";
import { formatRelativeTime, useI18n } from "../i18n";
import type { PresetSummary } from "../types";
import { CreatePresetDialog } from "./PresetBar";

/** 场景预设管理页：新建、复制、重命名、切换、删除独立路由预设。 */
export default function PresetsView({
  presets,
  busy,
  onSwitch,
  onCreate,
  onDuplicate,
  onRename,
  onDelete,
}: {
  presets: PresetSummary[];
  busy: boolean;
  onSwitch: (presetId: string) => void;
  onCreate: (name: string, fromCurrent: boolean, activate: boolean) => void;
  onDuplicate: (sourceId: string) => void;
  onRename: (presetId: string, name: string) => void;
  onDelete: (presetId: string) => void;
}) {
  const { locale, t } = useI18n();
  const [createOpen, setCreateOpen] = useState(false);
  const [createFromCurrent, setCreateFromCurrent] = useState(true);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [draftName, setDraftName] = useState("");

  function startRename(preset: PresetSummary) {
    setEditingId(preset.id);
    setDraftName(preset.name);
  }

  function commitRename(preset: PresetSummary) {
    const next = draftName.trim();
    setEditingId(null);
    if (next && next !== preset.name) {
      onRename(preset.id, next);
    }
  }

  return (
    <div className="presets-view">
      <section className="presets-head-card">
        <div className="presets-head-copy">
          <h2 className="presets-title">{t("preset.pageTitle")}</h2>
          <p className="presets-subtitle">{t("preset.pageSubtitle")}</p>
        </div>
        <div className="presets-head-actions">
          <button
            type="button"
            className="btn-secondary"
            disabled={busy}
            onClick={() => {
              setCreateFromCurrent(false);
              setCreateOpen(true);
            }}
          >
            {t("preset.createBlank")}
          </button>
          <button
            type="button"
            className="btn-primary"
            disabled={busy}
            onClick={() => {
              setCreateFromCurrent(true);
              setCreateOpen(true);
            }}
          >
            {t("preset.saveCurrentAsNew")}
          </button>
        </div>
      </section>

      <div className="presets-list">
        {presets.map((preset) => {
          const isEditing = editingId === preset.id;
          const canDelete = presets.length > 1;
          return (
            <article
              key={preset.id}
              className={`preset-card ${preset.active ? "is-active" : ""}`}
            >
              <div className="preset-card-main">
                <div className="preset-card-title-row">
                  {isEditing ? (
                    <input
                      type="text"
                      className="preset-rename-input"
                      autoFocus
                      maxLength={48}
                      value={draftName}
                      onChange={(e) => setDraftName(e.target.value)}
                      onBlur={() => commitRename(preset)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") commitRename(preset);
                        if (e.key === "Escape") setEditingId(null);
                      }}
                    />
                  ) : (
                    <h3
                      className="preset-card-name"
                      title={t("common.doubleClickRename")}
                      onDoubleClick={() => startRename(preset)}
                    >
                      {preset.name}
                    </h3>
                  )}
                  {preset.active && (
                    <span className="preset-active-badge">{t("preset.activeBadge")}</span>
                  )}
                </div>
                <div className="preset-card-meta">
                  <span>{t("preset.metaSources", { count: preset.source_count })}</span>
                  <span className="preset-meta-dot">·</span>
                  <span>{t("preset.metaChannels", { count: preset.channel_count })}</span>
                  <span className="preset-meta-dot">·</span>
                  <span>{t("preset.metaExternals", { count: preset.external_count })}</span>
                  <span className="preset-meta-dot">·</span>
                  <span>{t("preset.metaSends", { count: preset.send_count })}</span>
                  <span className="preset-meta-dot">·</span>
                  <span>{formatRelativeTime(locale, preset.updated_at_unix, "preset")}</span>
                </div>
              </div>

              <div className="preset-card-actions">
                {!preset.active && (
                  <button
                    type="button"
                    className="btn-primary preset-switch-btn"
                    disabled={busy}
                    onClick={() => onSwitch(preset.id)}
                  >
                    {t("preset.switch")}
                  </button>
                )}
                <button
                  type="button"
                  className="btn-secondary"
                  disabled={busy}
                  onClick={() => startRename(preset)}
                >
                  {t("preset.rename")}
                </button>
                <button
                  type="button"
                  className="btn-secondary"
                  disabled={busy}
                  onClick={() => onDuplicate(preset.id)}
                >
                  {t("preset.duplicate")}
                </button>
                <button
                  type="button"
                  className="btn-secondary preset-delete-btn"
                  disabled={busy || !canDelete}
                  title={canDelete ? t("preset.deleteTitle") : t("preset.deleteLastDisabled")}
                  onClick={() => {
                    if (
                      window.confirm(
                        t("preset.deleteConfirm", { name: preset.name }),
                      )
                    ) {
                      onDelete(preset.id);
                    }
                  }}
                >
                  {t("common.delete")}
                </button>
              </div>
            </article>
          );
        })}
      </div>

      <CreatePresetDialog
        open={createOpen}
        defaultFromCurrent={createFromCurrent}
        onClose={() => setCreateOpen(false)}
        onSubmit={onCreate}
      />
    </div>
  );
}
