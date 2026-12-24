import {
  createContext,
  useContext,
  useEffect,
  useMemo,
  type ReactNode,
} from "react";
import { en, type Strings } from "./locales/en";
import { zhCN } from "./locales/zh-CN";

export type LocaleId = "en" | "zh-CN";
export type LocalePreference = "auto" | LocaleId;

export type LocaleEntry = {
  id: LocaleId;
  nativeName: string;
  matchPrefixes: readonly string[];
};

export const LOCALE_LIST: readonly LocaleEntry[] = [
  { id: "en", nativeName: "English", matchPrefixes: ["en"] },
  { id: "zh-CN", nativeName: "简体中文", matchPrefixes: ["zh"] },
];

export const LOCALES: Record<LocaleId, Strings> = {
  en,
  "zh-CN": zhCN,
};

export function isLocaleId(value: unknown): value is LocaleId {
  return typeof value === "string" && Object.prototype.hasOwnProperty.call(LOCALES, value);
}

export function sanitizeLocalePreference(value: unknown): LocalePreference {
  if (value === "auto") return "auto";
  if (isLocaleId(value)) return value;
  return "auto";
}

function normalizeTag(tag: string): string {
  return tag.trim().replace(/_/g, "-").toLowerCase();
}

export function getSystemLanguages(): readonly string[] {
  if (typeof navigator === "undefined") return [];
  if (Array.isArray(navigator.languages) && navigator.languages.length > 0) {
    return navigator.languages;
  }
  return navigator.language ? [navigator.language] : [];
}

/**
 * Resolve a user preference to a concrete supported LocaleId.
 * Uses longest-prefix matching across candidate prefixes so regional variants
 * (e.g. a future `zh-tw`) are never shadowed by shorter prefixes (e.g. `zh`).
 */
export function resolveLocale(
  pref: LocalePreference,
  systemLanguages?: readonly string[],
  locales: readonly LocaleEntry[] = LOCALE_LIST,
): LocaleId {
  if (pref !== "auto" && locales.some((entry) => entry.id === pref)) {
    return pref;
  }
  const candidates = systemLanguages ?? getSystemLanguages();
  for (const raw of candidates) {
    const tag = normalizeTag(raw);
    if (!tag) continue;
    let best: { id: LocaleId; len: number } | undefined;
    for (const entry of locales) {
      for (const rawPrefix of entry.matchPrefixes) {
        const prefix = normalizeTag(rawPrefix);
        if (tag === prefix || tag.startsWith(`${prefix}-`)) {
          if (!best || prefix.length > best.len) {
            best = { id: entry.id, len: prefix.length };
          }
        }
      }
    }
    if (best) return best.id;
  }
  return "en";
}

export function localeNativeName(id: LocaleId): string {
  return LOCALE_LIST.find((entry) => entry.id === id)?.nativeName ?? id;
}

export function getStrings(locale: LocaleId = "en"): Strings {
  return LOCALES[locale] ?? en;
}

export function applyDocumentLang(locale: LocaleId): void {
  if (typeof document !== "undefined" && document.documentElement) {
    document.documentElement.lang = locale;
  }
}

export type I18nContextValue = {
  preference: LocalePreference;
  locale: LocaleId;
  systemLocale: LocaleId;
  strings: Strings;
  setPreference: (next: LocalePreference) => void;
};

const DEFAULT_I18N_VALUE: I18nContextValue = {
  preference: "auto",
  locale: "en",
  systemLocale: "en",
  strings: en,
  setPreference: () => {},
};

const I18nContext = createContext<I18nContextValue>(DEFAULT_I18N_VALUE);

export function I18nProvider({
  preference,
  onChangePreference,
  systemLanguages,
  children,
}: {
  preference: LocalePreference;
  onChangePreference: (next: LocalePreference) => void;
  systemLanguages?: readonly string[];
  children: ReactNode;
}) {
  const systemLocale = resolveLocale("auto", systemLanguages);
  const locale = resolveLocale(preference, systemLanguages);

  useEffect(() => {
    applyDocumentLang(locale);
  }, [locale]);

  const value = useMemo<I18nContextValue>(
    () => ({
      preference,
      locale,
      systemLocale,
      strings: getStrings(locale),
      setPreference: onChangePreference,
    }),
    [preference, locale, systemLocale, onChangePreference],
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nContextValue {
  return useContext(I18nContext);
}

export function useStrings(): Strings {
  return useContext(I18nContext).strings;
}
