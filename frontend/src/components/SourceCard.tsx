import { useState } from "react";
import { useI18n } from "../i18n";
import { formatDb, sendsForSource } from "../lib";
import { dspActiveStagesSummary, isDspActive } from "../lib/dspMath";
import type { DeviceBrief, RouteProfileSnapshot, SourceBrief } from "../types";
import PickerMenu, { type PickerGroup } from "./PickerMenu";
import { ChannelMapEditor, LoopToggle, VuMeter } from "./ui";

function stopProp(e: React.MouseEvent) {
  e.stopPropagation();
}

export default function SourceCard({
  source,
  device,
  route,
  meterL,
  meterR,
  icon,
  isOn,
  isSelected,
  silentHint,
  rebindGroups,
  onSwitchToDevice,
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
  source: SourceBrief;
  device?: DeviceBrief;
  route: RouteProfileSnapshot;
  meterL: number;
  meterR: number;
  icon?: string | null;
  isOn: boolean;
  isSelected: boolean;
  /** 非 null 时表示该进程回环无音频，给出建议改用同名设备捕获的候选列表 */
  silentHint?: DeviceBrief[] | null;
  /** 硬件音源重绑候选设备分组 */
  rebindGroups?: PickerGroup[];
  onSwitchToDevice?: (device: DeviceBrief) => void;
  onRebindDevice?: (deviceId: string) => void;
  onOpenRebind?: () => void;
  onToggle: (sourceId: string, on: boolean) => void;
  onSetGain: (sendId: string, gainDb: number) => void;
  onSetMuted: (sendId: string, muted: boolean) => void;
  onSetChannelMap: (sendId: string, channelMap: [number, number][]) => void;
  onRename: (sourceId: string, name: string) => void;
  onOpenDsp: () => void;
  onSelect: () => void;
}) {
  const { locale, t } = useI18n();
  const [optionsOpen, setOptionsOpen] = useState(false);
  const [editingName, setEditingName] = useState(false);
  const [nameDraft, setNameDraft] = useState(source.display_name);
  const dspActive = isDspActive(source.dsp);
  const sends = sendsForSource(route, source.id);
  const isHardwareSource =
    source.kind === "device_capture" || source.kind === "device_loopback";
  const expectedFlow = source.kind === "device_capture" ? "capture" : "render";
  const isUnavailable =
    isHardwareSource &&
    (!device ||
      device.flow !== expectedFlow ||
      device.status !== "active" ||
      device.compatibility === "unsupported");
  const statusLabel = device
    ? t(`deviceStatus.${device.status}` as
        | "deviceStatus.active"
        | "deviceStatus.unavailable"
        | "deviceStatus.unsupported"
        | "deviceStatus.error")
    : t("common.unavailable");

  function commitName() {
    const next = nameDraft.trim();
    setEditingName(false);
    if (next && next !== source.display_name) {
      onRename(source.id, next);
    } else {
      setNameDraft(source.display_name);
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
              {icon ? (
                <img src={icon} alt="" />
              ) : (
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
                  <path d="M15.54 8.46a5 5 0 0 1 0 7.07" />
                </svg>
              )}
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
                      setNameDraft(source.display_name);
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
                    setNameDraft(source.display_name);
                    setEditingName(true);
                  }}
                >
                  {source.display_name}
                </span>
              )}
              {isHardwareSource && isUnavailable && (
                <span className="node-subtext is-unavailable">
                  {t("card.status", { status: statusLabel })}
                </span>
              )}
            </div>
          </div>
          <div className="node-top-actions" onClick={stopProp}>
            <button
              type="button"
              className={`node-dsp-btn ${dspActive ? "is-active" : ""}`}
              title={dspActiveStagesSummary(source.dsp, locale)}
              onClick={onOpenDsp}
            >
              {dspActive && <span className="dsp-dot" />}
              <span>FX</span>
            </button>
            <LoopToggle
              checked={isOn}
              title={t("card.toggleSource")}
              onChange={(v) => onToggle(source.id, v)}
            />
          </div>
        </div>

        <div className="node-content-padding">
        <div className="node-channels-wrapper">
          <div className="node-channels-list">
            <VuMeter level={meterL} label="1 (L)" align="left" />
              <VuMeter level={meterR} label="2 (R)" align="left" />
            </div>
            <div
              className="socket socket-right"
              data-socket-id={source.id}
              data-node-type="source"
              data-node-id={source.id}
              title={t("card.socketSource")}
              onClick={stopProp}
            />
          </div>

          {isUnavailable && rebindGroups && onRebindDevice && (
            <div className="node-rebind-banner" onClick={stopProp}>
              <div className="rebind-banner-title">
                {t("card.unavailableBanner")}
              </div>
              <PickerMenu
                title={t("picker.rebindSourceTitle")}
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

          {silentHint && silentHint.length > 0 && (
            <div className="node-switch-hint" onClick={stopProp}>
              <div className="switch-hint-title">
                {t("card.silentHintTitle")}
              </div>
              <div className="switch-hint-devices">
                {silentHint.map((d) => (
                  <button
                    key={d.id}
                    className="switch-hint-btn"
                    onClick={() => onSwitchToDevice?.(d)}
                    title={t("card.switchToDeviceTitle", { name: d.name })}
                  >
                    {d.name}
                  </button>
                ))}
              </div>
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
            {isHardwareSource && rebindGroups && onRebindDevice && (
              <div className="option-row option-rebind-row">
                <span className="option-label">{t("card.boundDevice")}</span>
                <PickerMenu
                  title={t("picker.changeSourceTitle")}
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
              <span className="option-hint">{t("card.sourceUnwired")}</span>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
