import { useState } from "react";

import { LanguageSwitchPill, useRemoteI18n } from "../lib/i18n";
import type { ConnectionStatus } from "../lib/useRemoteConsole";
import { MoonIcon, RefreshIcon, SunIcon, WifiOffIcon } from "./Icons";

export type Theme = "light" | "dark";

function CornerThemeButton({ theme, onToggle }: { theme: Theme; onToggle: () => void }) {
  const { t } = useRemoteI18n();
  return (
    <div className="shell-corner-actions">
      <LanguageSwitchPill />
      <button
        type="button"
        className="icon-button"
        onClick={onToggle}
        aria-label={theme === "light" ? t("theme.toDark") : t("theme.toLight")}
        title={theme === "light" ? t("theme.toDark") : t("theme.toLight")}
      >
        {theme === "light" ? <MoonIcon /> : <SunIcon />}
      </button>
    </div>
  );
}

/** 扫码配对面板：携带 URL fragment 凭据完成首次配对（成功后重载走凭证 Cookie）。 */
export function PairingPanel({
  pairing,
  theme,
  onToggleTheme,
  onDone,
}: {
  pairing: { secret?: string; pin?: string };
  theme: Theme;
  onToggleTheme: () => void;
  onDone: () => void;
}) {
  const { t } = useRemoteI18n();
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const doPair = async (event?: React.FormEvent) => {
    event?.preventDefault();
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const body: Record<string, string> = {
        client_name: name.trim() || t("pair.defaultDevice"),
      };
      if (pairing.secret) body.secret = pairing.secret;
      if (pairing.pin) body.pin = pairing.pin;
      const response = await fetch("/api/auth/pair", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(body),
      });
      if (!response.ok) {
        const detail = await response.json().catch(() => null);
        throw new Error(
          detail?.message ?? t("pair.failedHttp", { status: response.status }),
        );
      }
      onDone();
    } catch (e) {
      setError(e instanceof Error ? e.message : t("pair.failed"));
    } finally {
      setBusy(false);
    }
  };

  return (
    <main className="remote-shell">
      <CornerThemeButton theme={theme} onToggle={onToggleTheme} />
      <form className="shell-card" onSubmit={(e) => void doPair(e)}>
        <img src="/loopmaster-logo.svg" alt="LoopMaster" className="cover-logo" />
        <div className="shell-brand">
          <h1>{t("pair.heading")}</h1>
          <span className="brand-sub">Remote</span>
        </div>
        <p className="shell-hint">{t("pair.hint")}</p>
        <label className="field-label" htmlFor="pair-device-name">
          {t("pair.deviceLabel")}
        </label>
        <input
          id="pair-device-name"
          className="pair-name"
          value={name}
          onChange={(event) => setName(event.target.value)}
          placeholder={t("pair.devicePlaceholder")}
          autoFocus
        />
        <button type="submit" className="primary-button pair-button" disabled={busy}>
          {busy ? t("pair.submitting") : t("pair.submit")}
        </button>
        {error && (
          <p className="pair-error" role="alert">
            {error}
          </p>
        )}
      </form>
    </main>
  );
}

/** 尚未获取快照时的封面视图（明确区分 connecting / reconnecting / revoked / disconnected）。 */
export function CoverScreen({
  status,
  revoked,
  theme,
  onToggleTheme,
  onReconnect,
}: {
  status: ConnectionStatus;
  revoked: boolean;
  theme: Theme;
  onToggleTheme: () => void;
  onReconnect: () => void;
}) {
  const { t } = useRemoteI18n();
  const title = revoked
    ? t("cover.revokedTitle")
    : status === "connecting"
      ? t("cover.connectingTitle")
      : status === "reconnecting"
        ? t("cover.reconnectingTitle")
        : t("cover.disconnectedTitle");

  const hint = revoked
    ? t("cover.revokedHint")
    : status === "connecting"
      ? t("cover.connectingHint")
      : t("cover.offlineHint");

  const dotClass = revoked ? "revoked" : status;

  return (
    <main className="remote-shell">
      <CornerThemeButton theme={theme} onToggle={onToggleTheme} />
      <section className="shell-card" aria-live="polite">
        <img src="/loopmaster-logo.svg" alt="LoopMaster" className="cover-logo" />
        <div className="shell-brand">
          <h1>LoopMaster</h1>
          <span className="brand-sub">Remote</span>
        </div>
        <div className={`cover-status-row ${dotClass}`}>
          {revoked ? (
            <WifiOffIcon className="cover-status-icon" />
          ) : (
            <span className={`status-dot ${dotClass}`} aria-hidden="true" />
          )}
          <span className="cover-status-text">{title}</span>
        </div>
        <p className="shell-hint">{hint}</p>
        {revoked ? (
          <button
            type="button"
            className="primary-button cover-action"
            onClick={() => window.location.reload()}
          >
            <RefreshIcon className="button-icon" />
            <span>{t("cover.reloadRetry")}</span>
          </button>
        ) : (
          (status === "reconnecting" || status === "disconnected") && (
            <button
              type="button"
              className="secondary-button cover-action"
              onClick={onReconnect}
            >
              <RefreshIcon className="button-icon" />
              <span>{t("cover.reconnectNow")}</span>
            </button>
          )
        )}
      </section>
    </main>
  );
}
