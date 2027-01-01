import { getCurrentWindow } from "@tauri-apps/api/window";
import { useI18n } from "../i18n";
import type { EngineStateBrief } from "../types";
import { isTauriRuntime } from "../runtime";

export default function TitleBar({
  engineState,
  onToggleEngine,
  muteLocalOutput = false,
  onToggleMuteLocalOutput,
  onToggleSidebar,
  sidebarCollapsed,
  isMaximized = false,
}: {
  engineState: EngineStateBrief;
  onToggleEngine: (running: boolean) => void;
  muteLocalOutput?: boolean;
  onToggleMuteLocalOutput?: (muted: boolean) => void;
  onToggleSidebar?: () => void;
  sidebarCollapsed?: boolean;
  isMaximized?: boolean;
}) {
  const { t } = useI18n();
  // 后端 as_str() 返回首字母大写（"Stopped" 等），前端匹配需大小写不敏感。
  const stateKey = engineState.state.toLowerCase();
  const badgeClass = `engine-status-badge ${engineState.running ? "active" : ""}`;
  const dotClass = `status-dot status-${stateKey}`;
  const stateLabel =
    {
      stopped: t("state.stopped"),
      running: t("state.running"),
      degraded: t("state.degraded"),
      reconnecting: t("state.reconnecting"),
      failed: t("state.failed"),
    }[stateKey] ?? engineState.state;

  // Vite 直开时没有 Tauri runtime；保留页面可渲染，窗口控制仅在桌面壳中启用。
  const appWindow = isTauriRuntime ? getCurrentWindow() : null;

  // 拖拽区域的事件处理：Tauri 2 使用 data-tauri-drag-region 属性实现拖动，
  // 需要 core:window:allow-start-dragging 权限。mousedown 命中可交互元素
  // (按钮/开关/输入)时停止事件冒泡，避免误触发拖动。
  function handleDragMouseDown(e: React.MouseEvent) {
    const target = e.target as HTMLElement;
    const interactive = target.closest("button, input, label.switch, a");
    if (interactive) {
      e.stopPropagation();
    }
  }

  async function handleMinimize() {
    if (!appWindow) return;
    try {
      await appWindow.minimize();
    } catch (err) {
      console.error("最小化窗口失败:", err);
    }
  }

  async function handleToggleMaximize() {
    if (!appWindow) return;
    try {
      const isMax = await appWindow.isMaximized();
      if (isMax) {
        await appWindow.unmaximize();
      } else {
        await appWindow.toggleMaximize();
      }
    } catch (err) {
      console.error("切换最大化失败:", err);
    }
  }

  async function handleClose() {
    if (!appWindow) return;
    // 后端 on_window_event 已拦截 CloseRequested 并 hide，前端调用 close 即可
    try {
      await appWindow.close();
    } catch (err) {
      console.error("关闭窗口失败:", err);
    }
  }

  return (
    <header
      className="titlebar"
      data-tauri-drag-region
      onMouseDown={handleDragMouseDown}
    >
      <div className="titlebar-left">
        <div className="brand-icon">
          <img src="/loopmaster-logo.svg" alt="" />
        </div>
        <span className="titlebar-app-name">LoopMaster</span>
        {onToggleSidebar && (
          <button
            type="button"
            className="sidebar-toggle"
            onClick={onToggleSidebar}
            aria-label={sidebarCollapsed ? t("titlebar.expandSidebar") : t("titlebar.collapseSidebar")}
            title={sidebarCollapsed ? t("titlebar.expandSidebar") : t("titlebar.collapseSidebar")}
          >
            <svg
              width="15"
              height="15"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.8"
              strokeLinecap="round"
              strokeLinejoin="round"
            >
              <rect x="3" y="4" width="18" height="16" rx="3" />
              <line x1="9" y1="4" x2="9" y2="20" />
              {!sidebarCollapsed && (
                <line x1="5.5" y1="8.5" x2="6.8" y2="8.5" />
              )}
            </svg>
          </button>
        )}
      </div>

      <div className="titlebar-center">
        <div className={badgeClass} id="engine-status-badge">
          <span className={dotClass} />
          <span>{t("titlebar.engineBadge", { state: stateLabel })}</span>
        </div>
        {engineState.last_error && (
          <span className="titlebar-error" title={engineState.last_error}>
            {t("titlebar.lastError", { error: engineState.last_error })}
          </span>
        )}
      </div>

      <div className="titlebar-right">
        {onToggleMuteLocalOutput && (
          <button
            type="button"
            className={`titlebar-local-mute-btn ${muteLocalOutput ? (engineState.running ? "is-active" : "is-armed") : ""}`}
            aria-pressed={muteLocalOutput}
            aria-label={t("titlebar.localMuteLabel")}
            title={
              muteLocalOutput
                ? engineState.running
                  ? t("titlebar.localMuteTitleActive")
                  : t("titlebar.localMuteTitleArmed")
                : t("titlebar.localMuteTitleOff")
            }
            onClick={() => onToggleMuteLocalOutput(!muteLocalOutput)}
          >
            {muteLocalOutput ? (
              <svg
                width="13"
                height="13"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinecap="round"
                strokeLinejoin="round"
                aria-hidden="true"
              >
                <polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" />
                <line x1="22" y1="9" x2="16" y2="15" />
                <line x1="16" y1="9" x2="22" y2="15" />
              </svg>
            ) : (
              <svg
                width="13"
                height="13"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinecap="round"
                strokeLinejoin="round"
                aria-hidden="true"
              >
                <polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" />
                <path d="M15.54 8.46a5 5 0 0 1 0 7.07" />
                <path d="M19.07 4.93a10 10 0 0 1 0 14.14" />
              </svg>
            )}
            <span className="titlebar-local-mute-label">
              {t("titlebar.localMuteLabel")}
            </span>
          </button>
        )}
        <label className="switch" title={t("titlebar.engineSwitch")}>
          <input
            type="checkbox"
            checked={engineState.running}
            onChange={(e) => onToggleEngine(e.target.checked)}
          />
          <span className="slider-round" />
        </label>
        {appWindow && <div className="window-controls">
          <button
            type="button"
            className="win-btn win-btn-min"
            onClick={handleMinimize}
            aria-label={t("titlebar.minimize")}
            title={t("titlebar.minimize")}
          >
            <svg width="10" height="10" viewBox="0 0 10 10">
              <line x1="0" y1="5" x2="10" y2="5" stroke="currentColor" strokeWidth="1" />
            </svg>
          </button>
          <button
            type="button"
            className="win-btn win-btn-max"
            onClick={handleToggleMaximize}
            aria-label={isMaximized ? t("titlebar.restore") : t("titlebar.maximize")}
            title={isMaximized ? t("titlebar.restore") : t("titlebar.maximize")}
          >
            {isMaximized ? (
              <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1">
                <path d="M2.5 2.5V0.5H9.5V7.5H7.5" />
                <rect x="0.5" y="2.5" width="7" height="7" />
              </svg>
            ) : (
              <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1">
                <rect x="0.5" y="0.5" width="9" height="9" />
              </svg>
            )}
          </button>
          <button
            type="button"
            className="win-btn win-btn-close"
            onClick={handleClose}
            aria-label={t("common.close")}
            title={t("titlebar.closeTitle")}
          >
            <svg width="10" height="10" viewBox="0 0 10 10">
              <line x1="0" y1="0" x2="10" y2="10" stroke="currentColor" strokeWidth="1" />
              <line x1="10" y1="0" x2="0" y2="10" stroke="currentColor" strokeWidth="1" />
            </svg>
          </button>
        </div>}
      </div>
    </header>
  );
}
