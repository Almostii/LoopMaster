import type { MonitorStatus } from "../lib/protocol";
import type { MonitorApi } from "../lib/useRemoteConsole";
import { ChevronDownIcon, HeadphonesIcon } from "./Icons";

const MONITOR_BUTTON_TEXT: Record<MonitorStatus, string> = {
  idle: "开始监听",
  connecting: "连接中…",
  playing: "监听中",
  degraded: "信号波动",
  reconnecting: "重连中…",
  permission_required: "需配对",
  failed: "重试监听",
};

function engineLabel(status: string): string {
  if (status === "running") return "运行中";
  if (status === "stopped") return "已停止";
  return status || "未知";
}

export interface MonitorDockProps {
  monitor: MonitorApi;
  engineStatus: string;
  sampleRate: number;
  selectedBus: string;
  onSelectBus: (busId: string) => void;
  busName: (busId: string) => string;
  offline: boolean;
}

export function MonitorDock({
  monitor,
  engineStatus,
  sampleRate,
  selectedBus,
  onSelectBus,
  busName,
  offline,
}: MonitorDockProps) {
  const showDiag =
    monitor.status !== "idle" &&
    (monitor.status !== "playing" || monitor.paused || monitor.diag.packets === 0);

  const buttonStateClass = monitor.paused ? "paused" : monitor.status;
  const buttonText = monitor.paused ? "点按播放" : MONITOR_BUTTON_TEXT[monitor.status];
  const busLocked = monitor.status !== "idle" && monitor.status !== "failed";
  const currentBus = selectedBus || monitor.availableBuses[0] || "";

  const handleToggle = () => {
    if (monitor.paused) {
      void monitor.resume();
    } else if (monitor.status === "idle" || monitor.status === "failed") {
      void monitor.start(currentBus || undefined);
    } else {
      void monitor.stop();
    }
  };

  return (
    <footer className="monitor-dock-wrap">
      {showDiag && (
        <div
          className={`monitor-diag-bar ${monitor.paused ? "paused" : monitor.status}`}
          role="status"
          aria-live="polite"
        >
          {monitor.status === "failed" && monitor.error ? (
            <span>{monitor.error}</span>
          ) : monitor.status === "permission_required" ? (
            <span>当前设备未获监听权限或需重新配对。</span>
          ) : (
            <span className="monitor-diag-mono">
              链路 {monitor.diag.connState} / ICE {monitor.diag.iceState} · 已收{" "}
              {monitor.diag.packets} 包
              {monitor.diag.audioLevel != null
                ? ` · 电平 ${Math.round(monitor.diag.audioLevel * 100)}%`
                : ""}
              {monitor.paused ? " · 浏览器已暂停，请点按播放" : ""}
            </span>
          )}
        </div>
      )}

      <div className="monitor-dock-capsule">
        {monitor.availableBuses.length > 0 ? (
          <div className="monitor-dock">
            <div className="monitor-dock-left">
              <HeadphonesIcon className="monitor-dock-icon" />
              {monitor.availableBuses.length > 1 ? (
                <div className={`select-wrap ${busLocked || offline ? "is-disabled" : ""}`}>
                  <span className="select-value" aria-hidden="true">
                    {busName(currentBus)}
                  </span>
                  <ChevronDownIcon className="select-chevron" />
                  <select
                    id="monitor-bus-select"
                    className="monitor-bus-select"
                    value={currentBus}
                    onChange={(e) => onSelectBus(e.target.value)}
                    disabled={busLocked || offline}
                    aria-label="选择无线监听通道"
                  >
                    {monitor.availableBuses.map((busId) => (
                      <option key={busId} value={busId}>
                        {busName(busId)}
                      </option>
                    ))}
                  </select>
                </div>
              ) : (
                <span className="monitor-bus-name">{busName(currentBus)}</span>
              )}
            </div>

            <button
              type="button"
              className={`monitor-toggle ${buttonStateClass}`}
              disabled={offline && !monitor.paused && monitor.status === "idle"}
              title={
                monitor.status === "playing" || monitor.status === "degraded"
                  ? `已收 ${monitor.packets} 包，点击停止监听`
                  : undefined
              }
              onClick={handleToggle}
            >
              <span className={`monitor-dot ${buttonStateClass}`} aria-hidden="true" />
              <span>{buttonText}</span>
            </button>
          </div>
        ) : (
          <div className="monitor-dock-idle">
            <span className="monitor-idle-dot" aria-hidden="true" />
            <span>
              引擎{engineLabel(engineStatus)} · {sampleRate} Hz ·{" "}
              {engineStatus === "stopped"
                ? "启动桌面端引擎后可开启无线监听"
                : "暂无可监听的输出通道"}
            </span>
          </div>
        )}
      </div>
    </footer>
  );
}
