import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { en } from "./locales/en";
import { ja } from "./locales/ja";
import { zhCN, type MessageKey } from "./locales/zh-CN";

export type { MessageKey };

export type Locale = "zh-CN" | "en" | "ja";
export type LanguagePreference = "auto" | Locale;

export const LOCALE_NATIVE_NAME: Record<Locale, string> = {
  "zh-CN": "简体中文",
  en: "English",
  ja: "日本語",
};

const DICTIONARIES: Record<Locale, Record<MessageKey, string>> = {
  "zh-CN": zhCN,
  en,
  ja,
};

export function normalizeLanguagePref(raw?: string | null): LanguagePreference {
  const value = (raw ?? "").trim();
  if (value === "zh-CN" || value === "zh" || value === "zh-Hans") return "zh-CN";
  if (value === "en" || value === "en-US" || value === "en-GB") return "en";
  if (value === "ja" || value === "ja-JP") return "ja";
  return "auto";
}

function getNavigatorLanguages(): readonly string[] {
  if (typeof navigator === "undefined") return [];
  if (Array.isArray(navigator.languages) && navigator.languages.length > 0) {
    return navigator.languages;
  }
  return navigator.language ? [navigator.language] : [];
}

/** 按用户偏好与系统语言列表解析最终生效的界面语言。 */
export function resolveLocale(
  pref: LanguagePreference,
  navigatorLanguages?: readonly string[],
): Locale {
  if (pref !== "auto") return pref;
  const list = navigatorLanguages ?? getNavigatorLanguages();
  for (const tag of list) {
    const lower = tag.trim().toLowerCase();
    if (lower.startsWith("zh")) return "zh-CN";
    if (lower.startsWith("ja")) return "ja";
    if (lower.startsWith("en")) return "en";
  }
  return "en";
}

export type TranslateFn = (
  key: MessageKey,
  vars?: Record<string, string | number>,
) => string;

export function translate(
  locale: Locale,
  key: MessageKey,
  vars?: Record<string, string | number>,
): string {
  const template = DICTIONARIES[locale][key] ?? zhCN[key] ?? key;
  if (!vars) return template;
  return template.replace(/\{(\w+)\}/g, (match, name: string) =>
    Object.prototype.hasOwnProperty.call(vars, name) ? String(vars[name]) : match,
  );
}

/** 跟随浏览器/系统语言变化并同步 `<html lang>` 属性。 */
export function useResolvedLocale(pref: LanguagePreference): Locale {
  const [sysLangs, setSysLangs] = useState<readonly string[]>(() =>
    getNavigatorLanguages(),
  );

  useEffect(() => {
    const onChange = () => setSysLangs(getNavigatorLanguages());
    window.addEventListener("languagechange", onChange);
    return () => window.removeEventListener("languagechange", onChange);
  }, []);

  const locale = useMemo(() => resolveLocale(pref, sysLangs), [pref, sysLangs]);

  useEffect(() => {
    document.documentElement.lang = locale;
  }, [locale]);

  return locale;
}

interface I18nContextValue {
  locale: Locale;
  preference: LanguagePreference;
  t: TranslateFn;
}

const I18nContext = createContext<I18nContextValue>({
  locale: "zh-CN",
  preference: "auto",
  t: (key, vars) => translate("zh-CN", key, vars),
});

export function I18nProvider({
  preference,
  locale: forcedLocale,
  children,
}: {
  preference: LanguagePreference;
  locale?: Locale;
  children: ReactNode;
}) {
  const resolved = useResolvedLocale(preference);
  const locale = forcedLocale ?? resolved;
  const t = useCallback<TranslateFn>(
    (key, vars) => translate(locale, key, vars),
    [locale],
  );
  const value = useMemo(
    () => ({ locale, preference, t }),
    [locale, preference, t],
  );
  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nContextValue {
  return useContext(I18nContext);
}

export function formatRelativeTime(
  locale: Locale,
  unix: number,
  kind: "preset" | "device",
): string {
  const isPreset = kind === "preset";
  if (!Number.isFinite(unix) || unix <= 0) {
    return translate(locale, isPreset ? "time.neverModified" : "time.neverActive");
  }
  const diffSec = Math.max(0, Math.floor(Date.now() / 1000 - unix));
  if (diffSec < 60) {
    return translate(locale, isPreset ? "time.justUpdated" : "time.justActive");
  }
  if (diffSec < 3600) {
    return translate(
      locale,
      isPreset ? "time.minsUpdated" : "time.minsActive",
      { n: Math.floor(diffSec / 60) },
    );
  }
  if (diffSec < 86400) {
    return translate(
      locale,
      isPreset ? "time.hoursUpdated" : "time.hoursActive",
      { n: Math.floor(diffSec / 3600) },
    );
  }
  return translate(
    locale,
    isPreset ? "time.daysUpdated" : "time.daysActive",
    { n: Math.floor(diffSec / 86400) },
  );
}
