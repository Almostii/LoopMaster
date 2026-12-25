import { useState } from "react";
import type { PresetSummary } from "../types";
import { CreatePresetDialog } from "./PresetBar";

function formatPresetTime(unix: number): string {
  if (!Number.isFinite(unix) || unix <= 0) return "尚未修改";
  const diffSec = Math.max(0, Math.floor(Date.now() / 1000 - unix));
  if (diffSec < 60) return "刚刚更新";
  if (diffSec < 3600) return `${Math.floor(diffSec / 60)} 分钟前更新`;
  if (diffSec < 86400) return `${Math.floor(diffSec / 3600)} 小时前更新`;
  return `${Math.floor(diffSec / 86400)} 天前更新`;
}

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
          <h2 className="presets-title">场景预设</h2>
          <p className="presets-subtitle">
            为不同场景（如游戏开黑、直播推流、会议办公）保存独立路由与增益配置；当前激活预设的所有改动自动保存。
          </p>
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
            新建空白预设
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
            保存当前为新预设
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
                      title="双击重命名"
                      onDoubleClick={() => startRename(preset)}
                    >
                      {preset.name}
                    </h3>
                  )}
                  {preset.active && <span className="preset-active-badge">当前使用中</span>}
                </div>
                <div className="preset-card-meta">
                  <span>{preset.source_count} 音源</span>
                  <span className="preset-meta-dot">·</span>
                  <span>{preset.channel_count} 输出通道</span>
                  <span className="preset-meta-dot">·</span>
                  <span>{preset.external_count} 外部输出</span>
                  <span className="preset-meta-dot">·</span>
                  <span>{preset.send_count} 连线</span>
                  <span className="preset-meta-dot">·</span>
                  <span>{formatPresetTime(preset.updated_at_unix)}</span>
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
                    切换
                  </button>
                )}
                <button
                  type="button"
                  className="btn-secondary"
                  disabled={busy}
                  onClick={() => startRename(preset)}
                >
                  重命名
                </button>
                <button
                  type="button"
                  className="btn-secondary"
                  disabled={busy}
                  onClick={() => onDuplicate(preset.id)}
                >
                  复制
                </button>
                <button
                  type="button"
                  className="btn-secondary preset-delete-btn"
                  disabled={busy || !canDelete}
                  title={canDelete ? "删除该预设" : "至少需要保留一个预设"}
                  onClick={() => {
                    if (
                      window.confirm(
                        `确定删除预设「${preset.name}」？此操作不可撤销。`,
                      )
                    ) {
                      onDelete(preset.id);
                    }
                  }}
                >
                  删除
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
