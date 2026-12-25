import { useEffect, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import type { AppSettings } from "../types";
import { checkLatestRelease, getAppVersion } from "../api";

/** GitHub 公开仓库更新源。 */
const UPDATE_REPO = "Almostii/LoopMaster";
const UPDATE_PAGE = `https://github.com/${UPDATE_REPO}/releases/latest`;

interface UpdateInfo {
  current: string;
  latest: string;
  hasUpdate: boolean;
  /** 最新版本的 Releases 页面地址。 */
  page: string;
}

/** 语义化版本号解析：支持 v1.2.3 / 1.2.3-beta.1+build。 */
function parseSemver(raw: string): { core: number[]; pre: string[] } {
  const withoutV = raw.trim().replace(/^v/i, "").split("+")[0] ?? "";
  const dashIdx = withoutV.indexOf("-");
  const coreStr = dashIdx >= 0 ? withoutV.slice(0, dashIdx) : withoutV;
  const preStr = dashIdx >= 0 ? withoutV.slice(dashIdx + 1) : "";
  const core = coreStr.split(".").map((part) => {
    const n = Number.parseInt(part, 10);
    return Number.isFinite(n) && n >= 0 ? n : 0;
  });
  const pre = preStr ? preStr.split(".").filter(Boolean) : [];
  return { core, pre };
}

/** 语义化版本号比较：v0.1.0 / 0.1.0 / v1.2.3-beta.1 均可；返回 a > b。 */
function isNewer(a: string, b: string): boolean {
  const pa = parseSemver(a);
  const pb = parseSemver(b);
  const coreLen = Math.max(pa.core.length, pb.core.length);
  for (let i = 0; i < coreLen; i++) {
    const na = pa.core[i] ?? 0;
    const nb = pb.core[i] ?? 0;
    if (na !== nb) return na > nb;
  }
  // 主版本相同时：正式版（无预发布后缀）高于预发布版。
  if (pa.pre.length === 0 && pb.pre.length === 0) return false;
  if (pa.pre.length === 0) return true;
  if (pb.pre.length === 0) return false;
  const preLen = Math.max(pa.pre.length, pb.pre.length);
  for (let i = 0; i < preLen; i++) {
    const ia = pa.pre[i];
    const ib = pb.pre[i];
    if (ia === undefined) return false;
    if (ib === undefined) return true;
    if (ia === ib) continue;
    const numA = /^\d+$/.test(ia);
    const numB = /^\d+$/.test(ib);
    if (numA && numB) return Number(ia) > Number(ib);
    if (numA !== numB) return !numA;
    return ia > ib;
  }
  return false;
}

/**
 * 基础设置页。
 * 数据来自 useLoopMaster 的 settings state，变更通过 onChange 上报并持久化。
 * 含"更新"区：检查 GitHub 公开仓库最新版本，可跳转下载。
 */
export default function SettingsView({
  settings,
  onChange,
}: {
  settings: AppSettings;
  onChange: (patch: Partial<AppSettings>) => void;
}) {
  const [checking, setChecking] = useState(false);
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [appVersion, setAppVersion] = useState<string>("");

  // 进入设置页时读取应用版本（用于关于卡片）
  useEffect(() => {
    let cancelled = false;
    void getAppVersion()
      .then((ver) => {
        if (!cancelled) setAppVersion(ver);
      })
      .catch(() => {
        if (!cancelled) setAppVersion("");
      });
    return () => {
      cancelled = true;
    };
  }, []);

  // 主题由 App.tsx 全局统一应用到根元素 data-theme。

  async function handleCheckUpdate() {
    setChecking(true);
    setError(null);
    setUpdate(null);
    try {
      const current = await getAppVersion();
      const release = await checkLatestRelease();
      setUpdate({
        current,
        latest: release.latest,
        hasUpdate: isNewer(release.latest, current),
        page: release.page,
      });
    } catch (e) {
      setError(`检查更新失败：${e instanceof Error ? e.message : String(e)}`);
    } finally {
      setChecking(false);
    }
  }

  function handleDownload(page?: string) {
    void openUrl(page ?? UPDATE_PAGE);
  }

  return (
    <div className="settings-view">
      <div className="about-card">
        <div className="about-logo">
          <img src="/loopmaster-logo.svg" alt="" />
        </div>
        <div className="about-name">LoopMaster</div>
        <div className="about-version">v{appVersion || "…"}</div>
        <div className="about-desc">Windows 音频路由工具</div>
        <div className="about-links">
          <button
            type="button"
            className="about-link"
            onClick={() => void openUrl("https://github.com/Almostii/LoopMaster")}
          >
            GitHub 仓库
          </button>
          <span className="about-link-sep">·</span>
          <button
            type="button"
            className="about-link"
            onClick={() => void openUrl("https://github.com/Almostii/LoopMaster/blob/main/LICENSE")}
          >
            用户协议
          </button>
        </div>
        <div className="about-copyright">
          © {new Date().getFullYear()} LoopMaster. All rights reserved.
        </div>
      </div>

      <div className="settings-section">
        <h3 className="settings-section-title">通用</h3>

        <div className="setting-row">
          <div className="setting-info">
            <div className="setting-label">外观主题</div>
            <div className="setting-desc">切换应用配色方案</div>
          </div>
          <div className="setting-control">
            <div className="theme-segmented" role="group" aria-label="外观主题">
              <button
                type="button"
                className={settings.theme !== "dark" ? "is-active" : ""}
                aria-pressed={settings.theme !== "dark"}
                onClick={() => onChange({ theme: "light" })}
              >
                浅色
              </button>
              <button
                type="button"
                className={settings.theme === "dark" ? "is-active" : ""}
                aria-pressed={settings.theme === "dark"}
                onClick={() => onChange({ theme: "dark" })}
              >
                深色
              </button>
            </div>
          </div>
        </div>

        <div className="setting-row">
          <div className="setting-info">
            <div className="setting-label">开机自启动</div>
            <div className="setting-desc">系统启动时自动运行 LoopMaster</div>
          </div>
          <div className="setting-control">
            <label className="switch" title="开机自启动">
              <input
                type="checkbox"
                checked={settings.start_on_boot}
                onChange={(e) => onChange({ start_on_boot: e.target.checked })}
              />
              <span className="slider-round" />
            </label>
          </div>
        </div>

        <div className="setting-row">
          <div className="setting-info">
            <div className="setting-label">启动时隐藏主窗口</div>
            <div className="setting-desc">仅驻留系统托盘，不弹出主窗口</div>
          </div>
          <div className="setting-control">
            <label className="switch" title="启动时隐藏主窗口">
              <input
                type="checkbox"
                checked={settings.launch_hidden}
                onChange={(e) => onChange({ launch_hidden: e.target.checked })}
              />
              <span className="slider-round" />
            </label>
          </div>
        </div>
      </div>

      <div className="settings-section">
        <h3 className="settings-section-title">更新</h3>

        <div className="setting-row">
          <div className="setting-info">
            <div className="setting-label">检查更新</div>
            <div className="setting-desc">
              当前版本 {(update?.current ?? appVersion) || "…"}，检查 {UPDATE_REPO} 是否有新版本
            </div>
          </div>
          <div className="setting-control">
            <button
              type="button"
              className="btn-secondary"
              disabled={checking}
              onClick={handleCheckUpdate}
            >
              {checking ? "检查中…" : "检查更新"}
            </button>
          </div>
        </div>

        {update && (
          <div className="setting-update-result">
            {update.hasUpdate ? (
              <>
                <div className="setting-update-new">发现新版本 {update.latest}（当前 {update.current}）</div>
                <button
                  type="button"
                  className="btn-secondary btn-download"
                  onClick={() => handleDownload(update.page)}
                >
                  去下载
                </button>
              </>
            ) : (
              <div className="setting-update-ok">已是最新版本（{update.current}）</div>
            )}
          </div>
        )}

        {error && <p className="setting-update-error">{error}</p>}
      </div>
    </div>
  );
}
