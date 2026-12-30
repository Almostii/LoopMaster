import { useRemoteI18n, type RemoteMessageKey } from "../lib/i18n";
import type { MonitorApi } from "../lib/useRemoteConsole";
import { ChevronDownIcon, HeadphonesIcon } from "./Icons";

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
  const { t } = useRemoteI18n();
  const showDiag =
    monitor.status !== "idle" &&
    (monitor.status !== "playing" || monitor.paused || monitor.diag.packets === 0);

  const buttonStateClass = monitor.paused ? "paused" : monitor.status;
  const buttonText = monitor.paused
    ? t("monitor.tapToPlay")
    : t(`monitor.${monitor.status}` as RemoteMessageKey);
  const engineLabel =
    engineStatus === "running"
      ? t("monitor.engineRunning")
      : engineStatus === "stopped"
        ? t("monitor.engineStopped")
        : engineStatus || t("monitor.engineUnknown");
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
            <span>{t("monitor.permHint")}</span>
          ) : (
            <span className="monitor-diag-mono">
              {t("monitor.diag", {
                conn: monitor.diag.connState,
                ice: monitor.diag.iceState,
                packets: monitor.diag.packets,
                level:
                  monitor.diag.audioLevel != null
                    ? t("monitor.diagLevel", {
                        pct: Math.round(monitor.diag.audioLevel * 100),
                      })
                    : "",
                paused: monitor.paused ? t("monitor.diagPaused") : "",
              })}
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
                    aria-label={t("monitor.selectBusAria")}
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
                  ? t("monitor.stopTitle", { packets: monitor.packets })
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
              {t("monitor.idleStatus", {
                status: engineLabel,
                rate: sampleRate,
                hint:
                  engineStatus === "stopped"
                    ? t("monitor.idleHintStopped")
                    : t("monitor.idleHintNoBus"),
              })}
            </span>
          </div>
        )}
      </div>
    </footer>
  );
}
