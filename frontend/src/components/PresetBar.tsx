import { useEffect, useState } from "react";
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
        <div className="modal-title">新建场景预设</div>
        <div className="modal-desc">
          保存独立的音源、输出通道、外部输出、增益与声道映射配置，切换即生效。
        </div>
        <form className="modal-form" onSubmit={handleFormSubmit}>
          <div className="modal-field">
            <label className="modal-label" htmlFor="preset-name-input">
              预设名称
            </label>
            <input
              id="preset-name-input"
              type="text"
              autoFocus
              maxLength={48}
              placeholder="例如：游戏开黑、直播推流、会议办公"
              value={name}
              onChange={(e) => setName(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") onClose();
              }}
            />
          </div>

          <div className="modal-field">
            <span className="modal-label">初始路由内容</span>
            <div className="preset-mode-seg" role="group" aria-label="初始路由内容">
              <button
                type="button"
                className={fromCurrent ? "is-active" : ""}
                aria-pressed={fromCurrent}
                onClick={() => setFromCurrent(true)}
              >
                复制当前路由
              </button>
              <button
                type="button"
                className={!fromCurrent ? "is-active" : ""}
                aria-pressed={!fromCurrent}
                onClick={() => setFromCurrent(false)}
              >
                新建空白预设
              </button>
            </div>
          </div>

          <label className="preset-activate-check">
            <input
              type="checkbox"
              checked={activate}
              onChange={(e) => setActivate(e.target.checked)}
            />
            <span>创建后立即切换到该预设</span>
          </label>

          <div className="modal-actions">
            <button type="button" className="btn-secondary" onClick={onClose}>
              取消
            </button>
            <button type="submit" className="btn-primary" disabled={!canSubmit}>
              创建预设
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
  const [createOpen, setCreateOpen] = useState(false);

  return (
    <>
      <div className="preset-bar" role="region" aria-label="场景预设切换">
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
                  ? `当前使用中：${preset.name}`
                  : `切换到「${preset.name}」（${preset.source_count} 音源 / ${preset.send_count} 连线）`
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
            title="新建场景预设"
          >
            + 新建
          </button>
          <button
            type="button"
            className="preset-bar-btn"
            onClick={onManage}
            title="打开预设管理页"
          >
            管理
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
