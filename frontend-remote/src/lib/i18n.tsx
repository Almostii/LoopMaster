import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";

export type RemoteLocale = "zh-CN" | "en" | "ja";
export type RemoteLangPref = "auto" | RemoteLocale;

const LANG_STORAGE_KEY = "loopmaster-remote-lang";

const zhCN = {
  "page.title": "LoopMaster Remote",
  "lang.aria": "选择语言",
  "lang.auto": "跟随系统",
  "lang.badge.zh-CN": "中",
  "lang.badge.en": "EN",
  "lang.badge.ja": "日",
  "theme.toDark": "切换到深色主题",
  "theme.toLight": "切换到浅色主题",
  "status.connecting": "连接中…",
  "status.connected": "已连接",
  "status.reconnecting": "重连中…",
  "status.disconnected": "未连接",
  "status.revoked": "已吊销",
  "nav.viewSwitch": "视图切换",
  "nav.tabs": "控制台分区",
  "nav.all": "全部",
  "nav.sources": "音源",
  "nav.channels": "输出通道",
  "nav.mutedCount": "{count} 静音",
  "preset.current": "当前预设：{name}",
  "preset.switchAria": "切换场景预设",
  "strip.volumeAria": "{label} 音量",
  "strip.mute": "静音 {label}",
  "strip.unmute": "取消静音 {label}",
  "strip.disabled": "已停用",
  "strip.unwired": "未连线",
  "strip.unconnected": "未连接",
  "strip.infinityMute": "静音负无穷分贝",
  "banner.revoked": "设备访问权限已被桌面端吊销，请重新扫码配对。",
  "banner.reconnecting": "与宿主的连接已中断，正在自动重连（推子已暂时锁定）。",
  "banner.disconnected": "当前处于离线状态（推子已暂时锁定）。",
  "banner.reload": "刷新页面",
  "banner.reconnect": "重连",
  "deck.sourcesCount": "{count} 路",
  "deck.outputsEmptyCount": "{names} 未连接",
  "deck.sourcesEmpty": "暂无音源，请在桌面端添加音源后自动同步。",
  "deck.channelsEmpty": "暂无输出通道，请在桌面端添加后自动同步。",
  "deck.outputsEmpty": "暂无已连接的外部输出",
  "kind.source.device_capture": "设备输入",
  "kind.source.process_loopback": "应用声音",
  "kind.source.device_loopback": "设备回环",
  "kind.source.vban": "网络节点",
  "kind.source.default": "音源",
  "kind.sink.vban": "网络节点",
  "kind.sink.device": "外部输出",
  "monitor.idle": "开始监听",
  "monitor.connecting": "连接中…",
  "monitor.playing": "监听中",
  "monitor.degraded": "信号波动",
  "monitor.reconnecting": "重连中…",
  "monitor.permission_required": "需配对",
  "monitor.failed": "重试监听",
  "monitor.tapToPlay": "点按播放",
  "monitor.engineRunning": "运行中",
  "monitor.engineStopped": "已停止",
  "monitor.engineUnknown": "未知",
  "monitor.permHint": "当前设备未获监听权限或需重新配对。",
  "monitor.diag": "链路 {conn} / ICE {ice} · 已收 {packets} 包{level}{paused}",
  "monitor.diagLevel": " · 电平 {pct}%",
  "monitor.diagPaused": " · 浏览器已暂停，请点按播放",
  "monitor.selectBusAria": "选择无线监听通道",
  "monitor.stopTitle": "已收 {packets} 包，点击停止监听",
  "monitor.idleStatus": "引擎{status} · {rate} Hz · {hint}",
  "monitor.idleHintStopped": "启动桌面端引擎后可开启无线监听",
  "monitor.idleHintNoBus": "暂无可监听的输出通道",
  "pair.defaultDevice": "我的设备",
  "pair.failedHttp": "配对失败（HTTP {status}）",
  "pair.failed": "配对失败，请重试。",
  "pair.heading": "配对 LoopMaster",
  "pair.hint": "输入此设备名称，完成后将自动保存局域网连接凭证。",
  "pair.deviceLabel": "设备名称",
  "pair.devicePlaceholder": "例如：我的手机 / iPad",
  "pair.submitting": "配对中…",
  "pair.submit": "完成配对",
  "cover.revokedTitle": "设备凭证已吊销",
  "cover.connectingTitle": "正在连接宿主…",
  "cover.reconnectingTitle": "连接已中断，正在重连…",
  "cover.disconnectedTitle": "无法连接宿主",
  "cover.revokedHint": "桌面端已移除该设备的访问权限。请在 LoopMaster 桌面端重新打开配对二维码并扫码授权。",
  "cover.connectingHint": "请稍候；若长时间无响应，请确认宿主已开启网络功能且与当前设备处于同一局域网。",
  "cover.offlineHint": "请确认宿主已开启网络功能、当前设备与宿主在同一局域网，并访问宿主的局域网地址。",
  "cover.reloadRetry": "刷新重试",
  "cover.reconnectNow": "立即重连",
  "err.wsNotReady": "控制连接未就绪",
  "err.signalTimeout": "信令 {action} 超时",
  "err.udpFailed": "UDP 音频未连通（ICE: {ice}），请确认同网段与防火墙 WebRTC UDP 放行",
  "err.linkFailed": "音频链路连接失败（检查防火墙对 UDP 的放行）",
  "err.monitorFailed": "监听失败",
  "err.noBus": "无可监听的输出通道（引擎未运行）",
} as const;

export type RemoteMessageKey = keyof typeof zhCN;

const en: Record<RemoteMessageKey, string> = {
  "page.title": "LoopMaster Remote",
  "lang.aria": "Select language",
  "lang.auto": "Follow System",
  "lang.badge.zh-CN": "中",
  "lang.badge.en": "EN",
  "lang.badge.ja": "日",
  "theme.toDark": "Switch to dark theme",
  "theme.toLight": "Switch to light theme",
  "status.connecting": "Connecting…",
  "status.connected": "Connected",
  "status.reconnecting": "Reconnecting…",
  "status.disconnected": "Offline",
  "status.revoked": "Revoked",
  "nav.viewSwitch": "View",
  "nav.tabs": "Console Sections",
  "nav.all": "All",
  "nav.sources": "Sources",
  "nav.channels": "Outputs",
  "nav.mutedCount": "{count} muted",
  "preset.current": "Preset: {name}",
  "preset.switchAria": "Switch preset",
  "strip.volumeAria": "{label} volume",
  "strip.mute": "Mute {label}",
  "strip.unmute": "Unmute {label}",
  "strip.disabled": "Disabled",
  "strip.unwired": "Unwired",
  "strip.unconnected": "Not connected",
  "strip.infinityMute": "Muted minus infinity dB",
  "banner.revoked": "Access was revoked by the desktop app. Scan the QR code again to pair.",
  "banner.reconnecting": "Lost connection to host. Reconnecting (faders locked).",
  "banner.disconnected": "Offline (faders locked).",
  "banner.reload": "Reload",
  "banner.reconnect": "Reconnect",
  "deck.sourcesCount": "{count} ch",
  "deck.outputsEmptyCount": "{names} unwired",
  "deck.sourcesEmpty": "No sources yet. Add them on desktop to sync automatically.",
  "deck.channelsEmpty": "No output channels yet. Add them on desktop to sync.",
  "deck.outputsEmpty": "No connected external outputs",
  "kind.source.device_capture": "Device Input",
  "kind.source.process_loopback": "App Audio",
  "kind.source.device_loopback": "Device Loopback",
  "kind.source.vban": "Network Node",
  "kind.source.default": "Source",
  "kind.sink.vban": "Network Node",
  "kind.sink.device": "External Output",
  "monitor.idle": "Listen",
  "monitor.connecting": "Connecting…",
  "monitor.playing": "Listening",
  "monitor.degraded": "Unstable",
  "monitor.reconnecting": "Reconnecting…",
  "monitor.permission_required": "Pair Required",
  "monitor.failed": "Retry",
  "monitor.tapToPlay": "Tap to Play",
  "monitor.engineRunning": "Running",
  "monitor.engineStopped": "Stopped",
  "monitor.engineUnknown": "Unknown",
  "monitor.permHint": "This device needs monitoring permission or re-pairing.",
  "monitor.diag": "Link {conn} / ICE {ice} · {packets} pkts{level}{paused}",
  "monitor.diagLevel": " · Level {pct}%",
  "monitor.diagPaused": " · Autoplay paused, tap to play",
  "monitor.selectBusAria": "Select monitoring channel",
  "monitor.stopTitle": "{packets} packets received — click to stop",
  "monitor.idleStatus": "Engine {status} · {rate} Hz · {hint}",
  "monitor.idleHintStopped": "Start the desktop engine to monitor wirelessly",
  "monitor.idleHintNoBus": "No output channels available",
  "pair.defaultDevice": "My Device",
  "pair.failedHttp": "Pairing failed (HTTP {status})",
  "pair.failed": "Pairing failed. Please try again.",
  "pair.heading": "Pair LoopMaster",
  "pair.hint": "Enter a name for this device to save your LAN access token.",
  "pair.deviceLabel": "Device Name",
  "pair.devicePlaceholder": "e.g. My Phone / iPad",
  "pair.submitting": "Pairing…",
  "pair.submit": "Complete Pairing",
  "cover.revokedTitle": "Access Revoked",
  "cover.connectingTitle": "Connecting to host…",
  "cover.reconnectingTitle": "Disconnected, reconnecting…",
  "cover.disconnectedTitle": "Unable to connect",
  "cover.revokedHint": "The desktop app removed access for this device. Re-open the pairing QR code on desktop to authorize again.",
  "cover.connectingHint": "Please wait. If this persists, verify networking is enabled on the host and you are on the same LAN.",
  "cover.offlineHint": "Verify networking is enabled on the host, both devices are on the same LAN, and the URL matches.",
  "cover.reloadRetry": "Reload",
  "cover.reconnectNow": "Reconnect Now",
  "err.wsNotReady": "Control connection not ready",
  "err.signalTimeout": "Signal {action} timed out",
  "err.udpFailed": "UDP audio blocked (ICE: {ice}). Check LAN subnet and WebRTC UDP firewall rule.",
  "err.linkFailed": "Audio link failed (check UDP firewall rules)",
  "err.monitorFailed": "Monitoring failed",
  "err.noBus": "No output channel available (engine stopped)",
};

const ja: Record<RemoteMessageKey, string> = {
  "page.title": "LoopMaster Remote",
  "lang.aria": "言語を選択",
  "lang.auto": "システムに従う",
  "lang.badge.zh-CN": "中",
  "lang.badge.en": "EN",
  "lang.badge.ja": "日",
  "theme.toDark": "ダークテーマに切り替え",
  "theme.toLight": "ライトテーマに切り替え",
  "status.connecting": "接続中…",
  "status.connected": "接続済み",
  "status.reconnecting": "再接続中…",
  "status.disconnected": "未接続",
  "status.revoked": "失効済み",
  "nav.viewSwitch": "表示切り替え",
  "nav.tabs": "コンソール表示",
  "nav.all": "すべて",
  "nav.sources": "ソース",
  "nav.channels": "出力",
  "nav.mutedCount": "{count} ミュート",
  "preset.current": "プリセット: {name}",
  "preset.switchAria": "プリセット切り替え",
  "strip.volumeAria": "{label} 音量",
  "strip.mute": "{label} をミュート",
  "strip.unmute": "{label} のミュートを解除",
  "strip.disabled": "無効",
  "strip.unwired": "未接続",
  "strip.unconnected": "未接続",
  "strip.infinityMute": "ミュート（マイナス無限大 dB）",
  "banner.revoked": "デスクトップ側でアクセス権限が取り消されました。再度 QR コードでペアリングしてください。",
  "banner.reconnecting": "ホストとの接続が切断されました。自動再接続中（フェーダー一時ロック）。",
  "banner.disconnected": "オフラインです（フェーダー一時ロック）。",
  "banner.reload": "再読み込み",
  "banner.reconnect": "再接続",
  "deck.sourcesCount": "{count} 系統",
  "deck.outputsEmptyCount": "{names} 未接続",
  "deck.sourcesEmpty": "ソースがありません。デスクトップで追加すると自動同期されます。",
  "deck.channelsEmpty": "出力チャンネルがありません。デスクトップで追加すると自動同期されます。",
  "deck.outputsEmpty": "接続済みの外部出力がありません",
  "kind.source.device_capture": "デバイス入力",
  "kind.source.process_loopback": "アプリ音声",
  "kind.source.device_loopback": "ループバック",
  "kind.source.vban": "ネットワーク",
  "kind.source.default": "ソース",
  "kind.sink.vban": "ネットワーク",
  "kind.sink.device": "外部出力",
  "monitor.idle": "モニター開始",
  "monitor.connecting": "接続中…",
  "monitor.playing": "モニター中",
  "monitor.degraded": "不安定",
  "monitor.reconnecting": "再接続中…",
  "monitor.permission_required": "要ペアリング",
  "monitor.failed": "再試行",
  "monitor.tapToPlay": "タップして再生",
  "monitor.engineRunning": "実行中",
  "monitor.engineStopped": "停止中",
  "monitor.engineUnknown": "不明",
  "monitor.permHint": "モニター権限がないか、再ペアリングが必要です。",
  "monitor.diag": "リンク {conn} / ICE {ice} · 受信 {packets} パケット{level}{paused}",
  "monitor.diagLevel": " · レベル {pct}%",
  "monitor.diagPaused": " · 自動再生停止中、タップして再生",
  "monitor.selectBusAria": "モニターチャンネルを選択",
  "monitor.stopTitle": "{packets} パケット受信中（クリックで停止）",
  "monitor.idleStatus": "エンジン{status} · {rate} Hz · {hint}",
  "monitor.idleHintStopped": "デスクトップでエンジンを開始するとモニターできます",
  "monitor.idleHintNoBus": "モニター可能な出力チャンネルがありません",
  "pair.defaultDevice": "マイデバイス",
  "pair.failedHttp": "ペアリング失敗 (HTTP {status})",
  "pair.failed": "ペアリングに失敗しました。再試行してください。",
  "pair.heading": "LoopMaster をペアリング",
  "pair.hint": "このデバイスの名前を入力すると、LAN アクセス権限が自動保存されます。",
  "pair.deviceLabel": "デバイス名",
  "pair.devicePlaceholder": "例: スマホ / iPad",
  "pair.submitting": "ペアリング中…",
  "pair.submit": "ペアリング完了",
  "cover.revokedTitle": "アクセス権限が失効しました",
  "cover.connectingTitle": "ホストへ接続中…",
  "cover.reconnectingTitle": "切断されました。再接続中…",
  "cover.disconnectedTitle": "ホストに接続できません",
  "cover.revokedHint": "デスクトップ側でこのデバイスが削除されました。再度 QR コードを読み取って認証してください。",
  "cover.connectingHint": "しばらくお待ちください。接続できない場合は、同一 LAN かホストのネットワーク設定を確認してください。",
  "cover.offlineHint": "ホストのネットワーク機能が有効で、同一 LAN から正しい URL にアクセスしているか確認してください。",
  "cover.reloadRetry": "再読み込み",
  "cover.reconnectNow": "今すぐ再接続",
  "err.wsNotReady": "制御接続が準備できていません",
  "err.signalTimeout": "シグナリング {action} がタイムアウトしました",
  "err.udpFailed": "UDP 音声が未接続 (ICE: {ice})。同一サブネットと WebRTC UDP ファイアウォールを確認してください",
  "err.linkFailed": "音声リンク接続に失敗しました（UDP ファイアウォール設定を確認）",
  "err.monitorFailed": "モニター開始に失敗しました",
  "err.noBus": "モニター可能な出力チャンネルがありません（エンジン停止中）",
};

const DICTS: Record<RemoteLocale, Record<RemoteMessageKey, string>> = {
  "zh-CN": zhCN,
  en,
  ja,
};

function readSystemLocale(): RemoteLocale {
  if (typeof navigator === "undefined") return "en";
  const list =
    Array.isArray(navigator.languages) && navigator.languages.length > 0
      ? navigator.languages
      : navigator.language
        ? [navigator.language]
        : [];
  for (const tag of list) {
    const lower = tag.trim().toLowerCase();
    if (lower.startsWith("zh")) return "zh-CN";
    if (lower.startsWith("ja")) return "ja";
    if (lower.startsWith("en")) return "en";
  }
  return "en";
}

function readInitialPref(): RemoteLangPref {
  try {
    const stored = window.localStorage.getItem(LANG_STORAGE_KEY);
    if (stored === "auto" || stored === "zh-CN" || stored === "en" || stored === "ja") {
      return stored;
    }
  } catch {
    /* ignore */
  }
  return "auto";
}

export function resolveRemoteLocale(pref: RemoteLangPref): RemoteLocale {
  return pref === "auto" ? readSystemLocale() : pref;
}

let activeRemoteLocale: RemoteLocale =
  typeof window !== "undefined" ? resolveRemoteLocale(readInitialPref()) : "en";

export function getActiveRemoteLocale(): RemoteLocale {
  return activeRemoteLocale;
}

export function remoteTranslate(
  locale: RemoteLocale,
  key: RemoteMessageKey,
  vars?: Record<string, string | number>,
): string {
  const tpl = DICTS[locale][key] ?? zhCN[key] ?? key;
  if (!vars) return tpl;
  return tpl.replace(/\{(\w+)\}/g, (match, name: string) =>
    Object.prototype.hasOwnProperty.call(vars, name) ? String(vars[name]) : match,
  );
}

export type RemoteTranslateFn = (
  key: RemoteMessageKey,
  vars?: Record<string, string | number>,
) => string;

interface RemoteI18nContextValue {
  locale: RemoteLocale;
  pref: RemoteLangPref;
  setPref: (next: RemoteLangPref) => void;
  t: RemoteTranslateFn;
}

const RemoteI18nContext = createContext<RemoteI18nContextValue>({
  locale: "en",
  pref: "auto",
  setPref: () => {},
  t: (k, v) => remoteTranslate("en", k, v),
});

export function RemoteI18nProvider({ children }: { children: ReactNode }) {
  const [pref, setPrefState] = useState<RemoteLangPref>(() => readInitialPref());
  const [sysTick, setSysTick] = useState(0);

  useEffect(() => {
    const onChange = () => setSysTick((n) => n + 1);
    window.addEventListener("languagechange", onChange);
    return () => window.removeEventListener("languagechange", onChange);
  }, []);

  const locale = useMemo(() => {
    void sysTick;
    return resolveRemoteLocale(pref);
  }, [pref, sysTick]);

  useEffect(() => {
    activeRemoteLocale = locale;
    document.documentElement.lang = locale;
    document.title = remoteTranslate(locale, "page.title");
  }, [locale]);

  const setPref = useCallback((next: RemoteLangPref) => {
    setPrefState(next);
    try {
      window.localStorage.setItem(LANG_STORAGE_KEY, next);
    } catch {
      /* ignore */
    }
  }, []);

  const t = useCallback<RemoteTranslateFn>(
    (key, vars) => remoteTranslate(locale, key, vars),
    [locale],
  );

  const value = useMemo(
    () => ({ locale, pref, setPref, t }),
    [locale, pref, setPref, t],
  );

  return (
    <RemoteI18nContext.Provider value={value}>
      {children}
    </RemoteI18nContext.Provider>
  );
}

export function useRemoteI18n(): RemoteI18nContextValue {
  return useContext(RemoteI18nContext);
}

export function LanguageSwitchPill({ className = "" }: { className?: string }) {
  const { locale, pref, setPref, t } = useRemoteI18n();
  const badgeKey = `lang.badge.${locale}` as RemoteMessageKey;
  return (
    <label
      className={`lang-pill-select ${className}`.trim()}
      title={t("lang.aria")}
      aria-label={t("lang.aria")}
    >
      <span className="lang-pill-code" aria-hidden="true">
        {t(badgeKey)}
      </span>
      <select
        className="lang-native-select"
        aria-label={t("lang.aria")}
        value={pref}
        onChange={(e) => setPref(e.target.value as RemoteLangPref)}
      >
        <option value="auto">{t("lang.auto")}</option>
        <option value="zh-CN">简体中文</option>
        <option value="en">English</option>
        <option value="ja">日本語</option>
      </select>
    </label>
  );
}
