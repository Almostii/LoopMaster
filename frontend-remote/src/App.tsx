import { useEffect, useState } from "react";

import {
  ChevronDownIcon,
  MoonIcon,
  RefreshIcon,
  SinkKindIcon,
  SourceKindIcon,
  SunIcon,
  VolumeOffIcon,
  VolumeOnIcon,
  WifiOffIcon,
  sinkKindLabel,
  sourceKindLabel,
} from "./components/Icons";
import { MonitorDock } from "./components/MonitorDock";
import { CoverScreen, PairingPanel, type Theme } from "./components/PairingAndCover";
import { VolumeBar } from "./components/VolumeBar";
import {
  LanguageSwitchPill,
  RemoteI18nProvider,
  useRemoteI18n,
  type RemoteMessageKey,
} from "./lib/i18n";
import type { OutputChannel, PresetBrief, RemoteState, Send, Source } from "./lib/protocol";
import { useRemoteConsole } from "./lib/useRemoteConsole";

type ViewMode = "all" | "sources" | "channels";

const THEME_STORAGE_KEY = "loopmaster-remote-theme";
const THEME_COLOR_LIGHT = "#f5f5f7";
const THEME_COLOR_DARK = "#121214";
const WIDE_MEDIA_QUERY = "(min-width: 860px)";

function readInitialTheme(): Theme {
  try {
    const stored = window.localStorage.getItem(THEME_STORAGE_KEY);
    if (stored === "light" || stored === "dark") return stored;
  } catch {
    /* 隐私模式或禁用存储时回退系统主题 */
  }
  return window.matchMedia?.("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

function applyThemeToDocument(theme: Theme): void {
  document.documentElement.setAttribute("data-theme", theme);
  const meta = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]');
  if (meta) {
    meta.content = theme === "dark" ? THEME_COLOR_DARK : THEME_COLOR_LIGHT;
  }
}

/** 主题：localStorage 优先，其次跟随系统；首帧同步写入 data-theme 与 theme-color。 */
function useTheme(): { theme: Theme; toggle: () => void } {
  const [theme, setTheme] = useState<Theme>(() => {
    const initial = readInitialTheme();
    applyThemeToDocument(initial);
    return initial;
  });

  useEffect(() => {
    applyThemeToDocument(theme);
    try {
      window.localStorage.setItem(THEME_STORAGE_KEY, theme);
    } catch {
      /* 忽略存储写入失败 */
    }
  }, [theme]);

  return {
    theme,
    toggle: () => setTheme((prev) => (prev === "light" ? "dark" : "light")),
  };
}

function useIsWideViewport(): boolean {
  const [isWide, setIsWide] = useState(() =>
    typeof window !== "undefined" ? window.matchMedia(WIDE_MEDIA_QUERY).matches : false,
  );

  useEffect(() => {
    const mq = window.matchMedia(WIDE_MEDIA_QUERY);
    const onChange = (event: MediaQueryListEvent) => setIsWide(event.matches);
    setIsWide(mq.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);

  return isWide;
}

function busName(state: RemoteState, busId: string): string {
  return state.output_channels.find((bus) => bus.id === busId)?.display_name ?? busId;
}

function findSink(state: RemoteState, sinkId: string) {
  return state.external_outputs.find((sink) => sink.id === sinkId);
}

/** 从 URL fragment（`#secret=...` 或 `#pin=...`）读取配对凭据；DEV 下支持 `?demo=pairing` 预览。 */
function usePairingFromUrl(): { secret?: string; pin?: string } | null {
  const [pairing, setPairing] = useState<{ secret?: string; pin?: string } | null>(() => {
    if (import.meta.env.DEV) {
      const demo = new URLSearchParams(window.location.search).get("demo");
      if (demo === "pairing") return { pin: "482916" };
    }
    return null;
  });

  useEffect(() => {
    const params = new URLSearchParams(window.location.hash.replace(/^#/, ""));
    const secret = params.get("secret");
    const pin = params.get("pin");
    if (secret || pin) {
      setPairing({ secret: secret ?? undefined, pin: pin ?? undefined });
    }
  }, []);

  return pairing;
}

function MuteButton({
  muted,
  disabled,
  label,
  onClick,
}: {
  muted: boolean;
  disabled: boolean;
  label: string;
  onClick: () => void;
}) {
  const { t } = useRemoteI18n();
  return (
    <button
      type="button"
      className={`mute-button ${muted ? "is-muted" : ""}`}
      disabled={disabled}
      aria-pressed={muted}
      aria-label={t(muted ? "strip.unmute" : "strip.mute", { label })}
      onClick={onClick}
    >
      {muted ? <VolumeOffIcon className="mute-icon" /> : <VolumeOnIcon className="mute-icon" />}
      <span>MUTE</span>
    </button>
  );
}

/**
 * 统一竖向通道条（音源与外部输出共用完全一致的纵向基准线）：
 * 顶部图标徽章 28px → 精简标识区 52px → 弹性液态方圆音量条（无框 dB 读数）→ 底部 MUTE 键 34px
 */
function SourceChannelStrip({
  source,
  send,
  targetName,
  offline,
  onGain,
  onMute,
}: {
  source: Source;
  send: Send;
  targetName: string;
  offline: boolean;
  onGain: (db: number) => void;
  onMute: (muted: boolean) => void;
}) {
  const { locale, t } = useRemoteI18n();
  const disabled = !send.enabled || offline;
  const routeLabel = `${source.display_name} → ${targetName}`;
  const subText = send.enabled ? targetName : `${targetName} · ${t("strip.disabled")}`;

  return (
    <article className={`channel-strip ${disabled ? "is-disabled" : ""}`}>
      <div className="strip-badge" title={sourceKindLabel(source.kind, locale)} aria-hidden="true">
        <SourceKindIcon kind={source.kind} className="kind-icon" />
      </div>

      <div className="strip-identity">
        <h3 className="strip-name" title={source.display_name}>
          {source.display_name}
        </h3>
        <div className="strip-route" title={subText}>
          {subText}
        </div>
      </div>

      <VolumeBar
        sendId={send.send_id}
        gainDb={send.gain_db}
        muted={send.muted}
        disabled={disabled}
        ariaLabel={t("strip.volumeAria", { label: routeLabel })}
        onGainChange={onGain}
      />

      <div className="strip-footer">
        <MuteButton
          muted={send.muted}
          disabled={disabled}
          label={routeLabel}
          onClick={() => onMute(!send.muted)}
        />
      </div>
    </article>
  );
}

function EmptySourceStrip({ source }: { source: Source }) {
  const { locale, t } = useRemoteI18n();
  return (
    <article className="channel-strip is-empty-strip">
      <div className="strip-badge" title={sourceKindLabel(source.kind, locale)} aria-hidden="true">
        <SourceKindIcon kind={source.kind} className="kind-icon" />
      </div>

      <div className="strip-identity">
        <h3 className="strip-name" title={source.display_name}>
          {source.display_name}
        </h3>
        <div className="strip-route">{t("strip.unwired")}</div>
      </div>

      <div className="capsule-unit is-empty">
        <div className="capsule-readout is-placeholder">—</div>
        <div className="fader-empty-well" aria-hidden="true">
          <span>{t("strip.unconnected")}</span>
        </div>
      </div>

      <div className="strip-footer">
        <div className="mute-spacer" aria-hidden="true" />
      </div>
    </article>
  );
}

function OutputChannelStrip({
  channel,
  send,
  targetName,
  targetKind,
  offline,
  onGain,
  onMute,
}: {
  channel: OutputChannel;
  send: Send;
  targetName: string;
  targetKind: string;
  offline: boolean;
  onGain: (db: number) => void;
  onMute: (muted: boolean) => void;
}) {
  const { locale, t } = useRemoteI18n();
  const disabled = !send.enabled || offline;
  const routeLabel = `${channel.display_name} → ${targetName}`;
  const kindSuffix = targetKind === "vban" ? " · VBAN" : "";
  const stateSuffix = send.enabled ? "" : ` · ${t("strip.disabled")}`;
  const subLabel = `${channel.display_name}${kindSuffix}${stateSuffix}`;

  return (
    <article className={`channel-strip is-output ${disabled ? "is-disabled" : ""}`}>
      <div
        className="strip-badge strip-badge--output"
        title={sinkKindLabel(targetKind, locale)}
        aria-hidden="true"
      >
        <SinkKindIcon kind={targetKind} className="kind-icon" />
      </div>

      <div className="strip-identity">
        <h3 className="strip-name" title={targetName}>
          {targetName}
        </h3>
        <div className="strip-route" title={subLabel}>
          {subLabel}
        </div>
      </div>

      <VolumeBar
        sendId={send.send_id}
        gainDb={send.gain_db}
        muted={send.muted}
        disabled={disabled}
        ariaLabel={t("strip.volumeAria", { label: routeLabel })}
        onGainChange={onGain}
      />

      <div className="strip-footer">
        <MuteButton
          muted={send.muted}
          disabled={disabled}
          label={routeLabel}
          onClick={() => onMute(!send.muted)}
        />
      </div>
    </article>
  );
}

function PresetSwitcher({
  presets,
  activeId,
  disabled,
  onSelect,
  className = "",
}: {
  presets: PresetBrief[];
  activeId?: string;
  disabled: boolean;
  onSelect: (presetId: string) => void;
  className?: string;
}) {
  const { t } = useRemoteI18n();
  if (presets.length <= 1) return null;
  const current = presets.find((p) => p.id === activeId) ?? presets[0];
  return (
    <div
      className={`preset-select-pill ${disabled ? "is-disabled" : ""} ${className}`.trim()}
      title={t("preset.current", { name: current.name })}
    >
      <span className="preset-select-dot" aria-hidden="true" />
      <span className="preset-select-label">{current.name}</span>
      <ChevronDownIcon className="select-chevron" />
      <select
        className="preset-native-select"
        aria-label={t("preset.switchAria")}
        disabled={disabled}
        value={current.id}
        onChange={(e) => onSelect(e.target.value)}
      >
        {presets.map((p) => (
          <option key={p.id} value={p.id}>
            {p.name}
          </option>
        ))}
      </select>
    </div>
  );
}

function ConsoleApp({ theme, toggleTheme }: { theme: Theme; toggleTheme: () => void }) {
  const { t } = useRemoteI18n();
  const { state, status, revoked, reconnect, setSendGain, setSendMuted, switchPreset, monitor } =
    useRemoteConsole();
  const isWide = useIsWideViewport();
  const [view, setView] = useState<ViewMode>(() =>
    typeof window !== "undefined" && window.matchMedia(WIDE_MEDIA_QUERY).matches
      ? "all"
      : "sources",
  );
  const [selectedBus, setSelectedBus] = useState<string>("");

  useEffect(() => {
    if (monitor.availableBuses.length === 0) {
      setSelectedBus("");
    } else if (!selectedBus || !monitor.availableBuses.includes(selectedBus)) {
      setSelectedBus(monitor.availableBuses[0]);
    }
  }, [monitor.availableBuses, selectedBus]);

  if (!state) {
    return (
      <CoverScreen
        status={status}
        revoked={revoked}
        theme={theme}
        onToggleTheme={toggleTheme}
        onReconnect={reconnect}
      />
    );
  }

  const offline = status !== "connected";
  const effectiveView: ViewMode = !isWide && view === "all" ? "sources" : view;
  const showSources = effectiveView === "all" || effectiveView === "sources";
  const showChannels = effectiveView === "all" || effectiveView === "channels";

  const sendsForSource = (sourceId: string) =>
    state.sends.filter((send) => send.source === sourceId);
  const sendsForChannel = (busId: string) =>
    state.sends.filter((send) => send.output_channel === busId && send.external_output);

  const sourceMutedCount = state.sends.filter((s) => s.source !== null && s.muted).length;
  const channelMutedCount = state.sends.filter(
    (s) => s.external_output !== null && s.muted,
  ).length;

  const connectedChannels = state.output_channels
    .map((channel) => ({ channel, sends: sendsForChannel(channel.id) }))
    .filter((item) => item.sends.length > 0);
  const emptyChannels = state.output_channels.filter(
    (channel) => sendsForChannel(channel.id).length === 0,
  );
  const outputSendCount = connectedChannels.reduce((sum, item) => sum + item.sends.length, 0);

  const statusText = revoked
    ? t("status.revoked")
    : t(`status.${status}` as RemoteMessageKey);
  const statusClass = revoked ? "revoked" : status;

  return (
    <div className="console">
      <header className="console-header">
        <div className="console-brand">
          <img src="/loopmaster-logo.svg" alt="" className="console-logo" />
          <span className="brand-wordmark">LoopMaster</span>
          <span className="brand-sub">Remote</span>
        </div>

        <nav className="segmented desktop-view-toggle" aria-label={t("nav.viewSwitch")}>
          <button
            type="button"
            className={effectiveView === "all" ? "is-active" : ""}
            aria-pressed={effectiveView === "all"}
            onClick={() => setView("all")}
          >
            {t("nav.all")}
          </button>
          <button
            type="button"
            className={effectiveView === "sources" ? "is-active" : ""}
            aria-pressed={effectiveView === "sources"}
            onClick={() => setView("sources")}
          >
            {t("nav.sources")}
          </button>
          <button
            type="button"
            className={effectiveView === "channels" ? "is-active" : ""}
            aria-pressed={effectiveView === "channels"}
            onClick={() => setView("channels")}
          >
            {t("nav.channels")}
          </button>
        </nav>

        <div className="console-header-right">
          {state.presets && state.presets.length > 1 && (
            <PresetSwitcher
              className="desktop-preset-pill"
              presets={state.presets}
              activeId={state.active_preset_id}
              disabled={offline}
              onSelect={switchPreset}
            />
          )}
          <div
            className={`conn-status ${statusClass}`}
            title={`rev ${state.state_revision} · ${state.sample_rate} Hz`}
            role="status"
          >
            <span className={`status-dot ${statusClass}`} aria-hidden="true" />
            <span>{statusText}</span>
          </div>
          <LanguageSwitchPill />
          <button
            type="button"
            className="icon-button"
            onClick={toggleTheme}
            aria-label={theme === "light" ? t("theme.toDark") : t("theme.toLight")}
            title={theme === "light" ? t("theme.toDark") : t("theme.toLight")}
          >
            {theme === "light" ? <MoonIcon /> : <SunIcon />}
          </button>
        </div>
      </header>

      <nav className="mobile-tabs-bar" aria-label={t("nav.tabs")}>
        {state.presets && state.presets.length > 1 && (
          <PresetSwitcher
            className="mobile-preset-pill"
            presets={state.presets}
            activeId={state.active_preset_id}
            disabled={offline}
            onSelect={switchPreset}
          />
        )}
        <div className="segmented segmented-full">
          <button
            type="button"
            className={effectiveView === "sources" ? "is-active" : ""}
            aria-pressed={effectiveView === "sources"}
            onClick={() => setView("sources")}
          >
            <span>{t("nav.sources")}</span>
            {sourceMutedCount > 0 && (
              <span className="tab-muted-note">
                {t("nav.mutedCount", { count: sourceMutedCount })}
              </span>
            )}
          </button>
          <button
            type="button"
            className={effectiveView === "channels" ? "is-active" : ""}
            aria-pressed={effectiveView === "channels"}
            onClick={() => setView("channels")}
          >
            <span>{t("nav.channels")}</span>
            {channelMutedCount > 0 && (
              <span className="tab-muted-note">
                {t("nav.mutedCount", { count: channelMutedCount })}
              </span>
            )}
          </button>
        </div>
      </nav>

      {offline && (
        <div className={`offline-banner ${statusClass}`} role="alert">
          <div className="offline-banner-text">
            <WifiOffIcon className="offline-banner-icon" />
            <span>
              {revoked
                ? t("banner.revoked")
                : status === "reconnecting"
                  ? t("banner.reconnecting")
                  : t("banner.disconnected")}
            </span>
          </div>
          {revoked ? (
            <button
              type="button"
              className="banner-action"
              onClick={() => window.location.reload()}
            >
              {t("banner.reload")}
            </button>
          ) : (
            <button type="button" className="banner-action" onClick={reconnect}>
              <RefreshIcon className="button-icon" />
              <span>{t("banner.reconnect")}</span>
            </button>
          )}
        </div>
      )}

      <main className="console-stage">
        <div className={`mixer-deck ${effectiveView === "all" ? "is-split" : "is-single"}`}>
          {showSources && (
            <section className="deck-bay deck-bay--sources" aria-label={t("nav.sources")}>
              <div className="deck-bay-head">
                <h2>{t("nav.sources")}</h2>
                <span className="deck-bay-meta">
                  {t("deck.sourcesCount", { count: state.sources.length })}
                  {sourceMutedCount > 0
                    ? ` · ${t("nav.mutedCount", { count: sourceMutedCount })}`
                    : ""}
                </span>
              </div>

              {state.sources.length === 0 ? (
                <div className="deck-empty">{t("deck.sourcesEmpty")}</div>
              ) : (
                <div className="deck-strips">
                  {state.sources.map((source) => {
                    const sends = sendsForSource(source.id);
                    if (sends.length === 0) {
                      return <EmptySourceStrip key={source.id} source={source} />;
                    }
                    if (sends.length === 1) {
                      const send = sends[0];
                      return (
                        <SourceChannelStrip
                          key={send.send_id}
                          source={source}
                          send={send}
                          targetName={busName(state, send.output_channel ?? "")}
                          offline={offline}
                          onGain={(db) => setSendGain(send.send_id, db)}
                          onMute={(muted) => setSendMuted(send.send_id, muted)}
                        />
                      );
                    }
                    return (
                      <div className="strip-group" key={source.id}>
                        {sends.map((send) => (
                          <SourceChannelStrip
                            key={send.send_id}
                            source={source}
                            send={send}
                            targetName={busName(state, send.output_channel ?? "")}
                            offline={offline}
                            onGain={(db) => setSendGain(send.send_id, db)}
                            onMute={(muted) => setSendMuted(send.send_id, muted)}
                          />
                        ))}
                      </div>
                    );
                  })}
                </div>
              )}
            </section>
          )}

          {showSources && showChannels && <div className="deck-divider" aria-hidden="true" />}

          {showChannels && (
            <section className="deck-bay deck-bay--outputs" aria-label={t("nav.channels")}>
              <div className="deck-bay-head">
                <h2>{t("nav.channels")}</h2>
                <span className="deck-bay-meta">
                  {t("deck.sourcesCount", { count: outputSendCount })}
                  {channelMutedCount > 0
                    ? ` · ${t("nav.mutedCount", { count: channelMutedCount })}`
                    : ""}
                  {emptyChannels.length > 0
                    ? ` · ${t("deck.outputsEmptyCount", {
                        names: emptyChannels.map((c) => c.display_name).join(", "),
                      })}`
                    : ""}
                </span>
              </div>

              {connectedChannels.length === 0 ? (
                <div className="deck-empty">
                  {state.output_channels.length === 0
                    ? t("deck.channelsEmpty")
                    : t("deck.outputsEmpty")}
                </div>
              ) : (
                <div className="deck-strips">
                  {connectedChannels.map(({ channel, sends }) => (
                    <div className="strip-group strip-group--output" key={channel.id}>
                      {sends.map((send) => {
                        const sink = findSink(state, send.external_output ?? "");
                        return (
                          <OutputChannelStrip
                            key={send.send_id}
                            channel={channel}
                            send={send}
                            targetName={sink?.display_name ?? send.external_output ?? ""}
                            targetKind={sink?.kind ?? "device"}
                            offline={offline}
                            onGain={(db) => setSendGain(send.send_id, db)}
                            onMute={(muted) => setSendMuted(send.send_id, muted)}
                          />
                        );
                      })}
                    </div>
                  ))}
                </div>
              )}
            </section>
          )}
        </div>
      </main>

      <MonitorDock
        monitor={monitor}
        engineStatus={state.engine_status}
        sampleRate={state.sample_rate}
        selectedBus={selectedBus}
        onSelectBus={setSelectedBus}
        busName={(id) => busName(state, id)}
        offline={offline}
      />
    </div>
  );
}

export default function App() {
  const pairing = usePairingFromUrl();
  const { theme, toggle: toggleTheme } = useTheme();

  return (
    <RemoteI18nProvider>
      {pairing ? (
        <PairingPanel
          pairing={pairing}
          theme={theme}
          onToggleTheme={toggleTheme}
          onDone={() => {
            window.location.hash = "";
            window.location.reload();
          }}
        />
      ) : (
        <ConsoleApp theme={theme} toggleTheme={toggleTheme} />
      )}
    </RemoteI18nProvider>
  );
}
