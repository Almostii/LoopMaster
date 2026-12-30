import { useState } from "react";
import { useI18n } from "../i18n";
import { formatDb, sendsForExternal } from "../lib";
import { dspActiveStagesSummary, isDspActive } from "../lib/dspMath";
import type { DeviceBrief, ExternalOutputBrief, RouteProfileSnapshot } from "../types";
import PickerMenu, { type PickerGroup } from "./PickerMenu";
import { ChannelMapEditor, LoopToggle, VuMeter } from "./ui";

function stopProp(e: React.MouseEvent) {
  e.stopPropagation();
}

export default function MonitorCard({
  external,
  device,
  route,
  meterL,
  meterR,
  isOn,
  isSelected,
  rebindGroups,
  onRebindDevice,
  onOpenRebind,
  onToggle,
  onSetGain,
  onSetMuted,
  onSetChannelMap,
  onRename,
  onOpenDsp,
  onSelect,
}: {
  external: ExternalOutputBrief;
  device: DeviceBrief | undefined;
  route: RouteProfileSnapshot;
  meterL: number;
  meterR: number;
  isOn: boolean;
  isSelected: boolean;
  /** 硬件输出重绑候选设备分组 */
  rebindGroups?: PickerGroup[];
  onRebindDevice?: (deviceId: string) => void;
  onOpenRebind?: () => void;
  onToggle: (externalId: string, on: boolean) => void;
  onSetGain: (sendId: string, gainDb: number) => void;
  onSetMuted: (sendId: string, muted: boolean) => void;
  onSetChannelMap: (sendId: string, channelMap: [number, number][]) => void;
  onRename: (externalId: string, name: string) => void;
  onOpenDsp: () => void;
  onSelect: () => void;
}) {
  const { locale, t } = useI18n();
  const [optionsOpen, setOptionsOpen] = useState(false);
  const [editingName, setEditingName] = useState(false);
  const [nameDraft, setNameDraft] = useState(external.display_name);
  const dspActive = isDspActive(external.dsp);
  const isVban = external.kind === "vban";
  const isUnavailable =
    !isVban &&
    (!device ||
      device.flow !== "render" ||
      device.status !== "active" ||
      device.compatibility !== "render_ready");
  const statusText = isVban
    ? t("card.vbanOutput")
    : t("card.status", {
        status: device
          ? t(
              `deviceStatus.${device.status}` as
                | "deviceStatus.active"
                | "deviceStatus.unavailable"
                | "deviceStatus.unsupported"
                | "deviceStatus.error",
            )
          : t("common.unavailable"),
      });
  const sends = sendsForExternal(route, external.id);

  function commitName() {
    const next = nameDraft.trim();
    setEditingName(false);
    if (next && next !== external.display_name) {
      onRename(external.id, next);
    } else {
      setNameDraft(external.display_name);
    }
  }

  return (
    <div
      className={`node-card ${isOn ? "" : "is-disabled"} ${isUnavailable ? "is-unavailable" : ""} ${isSelected ? "is-selected" : ""}`}
      onClick={(e) => {
        e.stopPropagation();
        onSelect();
      }}
    >
      <div className="node-card-body">
        <div className="node-top-row">
          <div className="node-info-left">
            <div className="node-app-icon">
              <svg
                width="18"
                height="18"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinecap="round"
                strokeLinejoin="round"
              >
                <polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" />
                <line x1="15.54" y1="8.46" x2="19" y2="4" />
                <line x1="17.5" y1="9" x2="21" y2="7" />
                <line x1="13.5" y1="11" x2="21" y2="13" />
              </svg>
            </div>
            <div className="node-title-group">
              {editingName ? (
                <input
                  className="node-title-input"
                  autoFocus
                  value={nameDraft}
                  onChange={(e) => setNameDraft(e.target.value)}
                  onBlur={commitName}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") commitName();
                    if (e.key === "Escape") {
                      setNameDraft(external.display_name);
                      setEditingName(false);
                    }
                  }}
                  onClick={stopProp}
                />
              ) : (
                <span
                  className="node-title"
                  title={t("common.doubleClickRename")}
                  onDoubleClick={(e) => {
                    e.stopPropagation();
                    setNameDraft(external.display_name);
                    setEditingName(true);
                  }}
                >
                  {external.display_name}
                </span>
              )}
              <span className={`node-subtext ${isUnavailable ? "is-unavailable" : ""}`}>
                {statusText}
              </span>
            </div>
          </div>
          <div className="node-top-actions" onClick={stopProp}>
            <button
              type="button"
              className={`node-dsp-btn ${dspActive ? "is-active" : ""}`}
              title={dspActiveStagesSummary(external.dsp, locale)}
              onClick={onOpenDsp}
            >
              {dspActive && <span className="dsp-dot" />}
              <span>FX</span>
            </button>
            <LoopToggle
              checked={isOn}
              title={t("card.toggleMonitor")}
              onChange={(v) => onToggle(external.id, v)}
            />
          </div>
        </div>

        <div className="node-content-padding">
          <div className="node-channels-wrapper">
            <div
              className="socket socket-left"
              data-socket-id={`${external.id}-in`}
              data-node-type="external"
              data-node-id={external.id}
              title={t("card.socketIn")}
              onClick={stopProp}
            />
            <div className="node-channels-list">
              <VuMeter level={meterL} label="Channel 1 (L)" align="right" />
              <VuMeter level={meterR} label="Channel 2 (R)" align="right" />
            </div>
          </div>

          {isUnavailable && rebindGroups && onRebindDevice && (
            <div className="node-rebind-banner" onClick={stopProp}>
              <div className="rebind-banner-title">
                {t("card.unavailableBanner")}
              </div>
              <PickerMenu
                title={t("picker.rebindMonitorTitle")}
                trigger={
                  <button type="button" className="rebind-btn">
                    {t("card.rebindBtn")}
                  </button>
                }
                groups={rebindGroups}
                onSelect={onRebindDevice}
                onOpen={onOpenRebind}
              />
            </div>
          )}

          <div
            className={`node-options-toggle ${optionsOpen ? "open" : ""}`}
            onClick={(e) => {
              e.stopPropagation();
              setOptionsOpen((v) => !v);
            }}
          >
            <svg
              width="12"
              height="12"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              strokeWidth="2"
            >
              <polyline points="9 18 15 12 9 6" />
            </svg>
            <span>{t("common.options")}</span>
          </div>
          <div className={`node-options-content ${optionsOpen ? "show" : ""}`} onClick={stopProp}>
            {!isVban && rebindGroups && onRebindDevice && (
              <div className="option-row option-rebind-row">
                <span className="option-label">{t("card.boundDevice")}</span>
                <PickerMenu
                  title={t("picker.changeMonitorTitle")}
                  trigger={
                    <button type="button" className="rebind-inline-btn">
                      {t("card.changeDeviceBtn")}
                    </button>
                  }
                  groups={rebindGroups}
                  onSelect={onRebindDevice}
                  onOpen={onOpenRebind}
                />
              </div>
            )}
            {sends.length > 0 ? sends.map((send, index) => (
              <div className="send-options" key={send.id}>
                <div className="send-options-title">
                  {t("card.sendTitle", { index: index + 1 })}
                </div>
                <div className="option-row">
                  <span className="option-label">{t("card.gainLabel")}</span>
                  <div className="option-control-group">
                    <input
                      type="range"
                      className="device-slider"
                      min={-24}
                      max={12}
                      step={0.5}
                      value={send.gain_db}
                      onChange={(e) => onSetGain(send.id, Number(e.target.value))}
                    />
                    <span className="option-val">{formatDb(send.gain_db)}</span>
                  </div>
                </div>
                <div className="option-row">
                  <span className="option-label">{t("card.muteLabel")}</span>
                  <label className="switch switch-sm switch-danger" title={t("card.toggleMute")}>
                    <input
                      type="checkbox"
                      checked={send.muted}
                      onChange={(e) => onSetMuted(send.id, e.target.checked)}
                    />
                    <span className="slider-round" />
                  </label>
                </div>
                <ChannelMapEditor
                  channelMap={send.channel_map}
                  onChange={(next) => onSetChannelMap(send.id, next)}
                />
              </div>
            )) : (
              <span className="option-hint">{t("card.monitorUnwired")}</span>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
