import { describe, expect, it } from "vitest";
import { en } from "./locales/en";
import { ja } from "./locales/ja";
import { zhCN } from "./locales/zh-CN";
import { normalizeLanguagePref, resolveLocale, translate } from "./index";

function extractPlaceholders(text: string): string[] {
  const matches = text.match(/\{(\w+)\}/g) ?? [];
  return Array.from(new Set(matches)).sort();
}

describe("i18n", () => {
  it("resolves auto preference from system language list with English fallback", () => {
    expect(resolveLocale("auto", ["zh-CN"])).toBe("zh-CN");
    expect(resolveLocale("auto", ["zh-TW"])).toBe("zh-CN");
    expect(resolveLocale("auto", ["ja-JP"])).toBe("ja");
    expect(resolveLocale("auto", ["en-US"])).toBe("en");
    expect(resolveLocale("auto", ["fr-FR"])).toBe("en");
    expect(resolveLocale("auto", ["de-DE", "ja"])).toBe("ja");
    expect(resolveLocale("auto", [])).toBe("en");

    expect(resolveLocale("ja", ["zh-CN"])).toBe("ja");
    expect(resolveLocale("en", ["ja-JP"])).toBe("en");
    expect(resolveLocale("zh-CN", ["en-US"])).toBe("zh-CN");
    expect(normalizeLanguagePref("unknown")).toBe("auto");
  });

  it("keeps identical keys, non-empty strings, and matching placeholders across locales", () => {
    const zhKeys = Object.keys(zhCN).sort() as Array<keyof typeof zhCN>;
    const enKeys = Object.keys(en).sort();
    const jaKeys = Object.keys(ja).sort();

    expect(enKeys).toEqual(zhKeys);
    expect(jaKeys).toEqual(zhKeys);

    for (const key of zhKeys) {
      expect(zhCN[key].length, `empty zhCN:${key}`).toBeGreaterThan(0);
      expect(en[key].length, `empty en:${key}`).toBeGreaterThan(0);
      expect(ja[key].length, `empty ja:${key}`).toBeGreaterThan(0);

      const expectedVars = extractPlaceholders(zhCN[key]);
      expect(extractPlaceholders(en[key]), `vars mismatch en:${key}`).toEqual(expectedVars);
      expect(extractPlaceholders(ja[key]), `vars mismatch ja:${key}`).toEqual(expectedVars);
    }
  });

  it("interpolates placeholder variables cleanly", () => {
    expect(translate("en", "dsp.latencyDenoise", { ms: 10 })).toBe(
      "+10 ms · RNNoise",
    );
    expect(translate("ja", "preset.deleteConfirm", { name: "配信" })).toBe(
      "プリセット「配信」を削除しますか？元に戻せません。",
    );
    expect(translate("zh-CN", "router.defaultChannelName", { index: 2 })).toBe(
      "输出通道 2",
    );
  });
});
