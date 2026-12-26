import { useCallback } from "react";
import type { Vendor } from "../api/bindings";
import { usePrefs, type Lang } from "../lib/prefs";
import { vendorName } from "../lib/vendor";
import { en } from "./en";
import { projectsEn } from "./projects.en";
import { projectsPt, type ProjectsKey } from "./projects.pt-BR";
import { ptBR, type MessageKey as BaseKey } from "./pt-BR";
import type { StudioKey } from "./studio.pt-BR";

/** Base keys ship with the landing screen; studio keys arrive with their route chunk (i18n/studio.ts). */
export type MessageKey = BaseKey | ProjectsKey | StudioKey;
export type Params = Record<string, string | number>;
/** Plural keys are called by their base: `t("providers.add.success", { count })`. */
type PluralBase<K> = K extends `${infer B}_other` ? B : never;
export type Key = MessageKey | PluralBase<MessageKey>;
export type T = (key: Key, params?: Params) => string;

const dicts: Record<Lang, Record<string, string>> = { "pt-BR": { ...ptBR, ...projectsPt }, en: { ...en, ...projectsEn } };

/** Adds the strings of a lazily loaded screen (studio chunk). */
export function addStrings(pt: Record<string, string>, english: Record<string, string>) {
  Object.assign(dicts["pt-BR"], pt);
  Object.assign(dicts.en, english);
}

/**
 * `{{name}}` interpolation and `_one`/`_other` plurals on `count`, the same key format as
 * i18next (design §5), so swapping in i18next later needs no key change.
 */
export function translate(lang: Lang, key: string, params?: Params): string {
  const dict = dicts[lang];
  let k = key;
  if (typeof params?.count === "number") {
    const plural = `${key}_${new Intl.PluralRules(lang).select(params.count)}`;
    k = plural in dict ? plural : `${key}_other` in dict ? `${key}_other` : key;
  }
  const text = dict[k] ?? key;
  return text.replace(/\{\{(\w+)\}\}/g, (_, name: string) => {
    const v = params?.[name];
    return typeof v === "number" ? new Intl.NumberFormat(lang).format(v) : (v ?? "");
  });
}

/** Translated text for a key the core sent (`message_key`), if this build knows it. */
export function hasKey(key: string): key is MessageKey {
  return key in dicts["pt-BR"];
}

/** Text of a core error (design §9). `context` fills params the core left out (vendor, host). */
export function errorText(t: T, e: { code: string; message_key: string; params: Record<string, string> }, context: Params = {}) {
  const params: Params = { code: e.code, ...context, ...e.params };
  // A vendor id (`openai_compat`) is shown by name; a name the core already chose stays as is.
  if (typeof params.vendor === "string" && params.vendor in VENDOR_IDS) params.vendor = vendorName(params.vendor as Vendor, t);
  return t(hasKey(e.message_key) ? e.message_key : "errors.unknown", params);
}

const VENDOR_IDS = { anthropic: 1, openai: 1, gemini: 1, openrouter: 1, openai_compat: 1, ollama: 1, lmstudio: 1, claude_code: 1, codex: 1, opencode: 1, antigravity: 1 } satisfies Record<Vendor, 1>;

export function useT(): T {
  const { lang } = usePrefs();
  return useCallback<T>((key, params) => translate(lang, key, params), [lang]);
}
