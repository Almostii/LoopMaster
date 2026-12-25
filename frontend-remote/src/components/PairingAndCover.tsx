import { useState } from "react";

import type { ConnectionStatus } from "../lib/useRemoteConsole";
import { MoonIcon, RefreshIcon, SunIcon, WifiOffIcon } from "./Icons";

export type Theme = "light" | "dark";

function CornerThemeButton({ theme, onToggle }: { theme: Theme; onToggle: () => void }) {
  return (
    <button
      type="button"
      className="icon-button shell-theme-toggle"
      onClick={onToggle}
      aria-label={theme === "light" ? "切换到深色主题" : "切换到浅色主题"}
      title={theme === "light" ? "切换到深色主题" : "切换到浅色主题"}
    >
      {theme === "light" ? <MoonIcon /> : <SunIcon />}
    </button>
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
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const doPair = async (event?: React.FormEvent) => {
    event?.preventDefault();
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const body: Record<string, string> = { client_name: name.trim() || "我的设备" };
      if (pairing.secret) body.secret = pairing.secret;
      if (pairing.pin) body.pin = pairing.pin;
      const response = await fetch("/api/auth/pair", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(body),
      });
      if (!response.ok) {
        const detail = await response.json().catch(() => null);
        throw new Error(detail?.message ?? `配对失败（HTTP ${response.status}）`);
      }
      onDone();
    } catch (e) {
      setError(e instanceof Error ? e.message : "配对失败，请重试。");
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
          <h1>配对 LoopMaster</h1>
          <span className="brand-sub">Remote</span>
        </div>
        <p className="shell-hint">输入此设备名称，完成后将自动保存局域网连接凭证。</p>
        <label className="field-label" htmlFor="pair-device-name">
          设备名称
        </label>
        <input
          id="pair-device-name"
          className="pair-name"
          value={name}
          onChange={(event) => setName(event.target.value)}
          placeholder="例如：我的手机 / iPad"
          autoFocus
        />
        <button type="submit" className="primary-button pair-button" disabled={busy}>
          {busy ? "配对中…" : "完成配对"}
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
  const title = revoked
    ? "设备凭证已吊销"
    : status === "connecting"
      ? "正在连接宿主…"
      : status === "reconnecting"
        ? "连接已中断，正在重连…"
        : "无法连接宿主";

  const hint = revoked
    ? "桌面端已移除该设备的访问权限。请在 LoopMaster 桌面端重新打开配对二维码并扫码授权。"
    : status === "connecting"
      ? "请稍候；若长时间无响应，请确认宿主已开启网络功能且与当前设备处于同一局域网。"
      : "请确认宿主已开启网络功能、当前设备与宿主在同一局域网，并访问宿主的局域网地址。";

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
            <span>刷新重试</span>
          </button>
        ) : (
          (status === "reconnecting" || status === "disconnected") && (
            <button
              type="button"
              className="secondary-button cover-action"
              onClick={onReconnect}
            >
              <RefreshIcon className="button-icon" />
              <span>立即重连</span>
            </button>
          )
        )}
      </section>
    </main>
  );
}
