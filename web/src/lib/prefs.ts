import { useSyncExternalStore } from "react";
import { DARK_THEMES, LIGHT_THEMES, type DarkTheme, type LightTheme } from "./themes";

/** Display preferences, kept in the interface's localStorage (plan D15). Never holds a secret. */
export type Theme = "system" | "light" | "dark";
export type Lang = "pt-BR" | "en";
/** `lastRoute` is a page only (`/chat`), never a thread or provider id: nothing about content on disk. */
export type Prefs = {
  theme: Theme;
  /** The palette of each side: "Sistema" switches between the two (design M3 4.1). */
  lightTheme: LightTheme;
  darkTheme: DarkTheme;
  lang: Lang;
  dismissedLocalFound: boolean;
  lastRoute: string;
  /** The one-time M2 banner "Suas conversas agora são com o agente…" was closed (plan C-1). */
  m2IntroSeen: boolean;
  /** How the list of conversations is organised (design M3 5.1). */
  listMode: "projects" | "bots";
  /** The changes panel of a project session is open (5.4). */
  showChanges: boolean;
};
const PAGES = ["/chat", "/agents", "/providers", "/mcp", "/costs", "/settings"];

const KEY = "oly.prefs";

function systemLang(): Lang {
  const l = navigator.language.toLowerCase();
  if (l.startsWith("pt")) return "pt-BR";
  return "en";
}

function load(): Prefs {
  const base: Prefs = { theme: "system", lightTheme: "nevoa", darkTheme: "grafite", lang: systemLang(), dismissedLocalFound: false, lastRoute: "/chat", m2IntroSeen: false, listMode: "bots", showChanges: true };
  try {
    const p = { ...base, ...(JSON.parse(localStorage.getItem(KEY) ?? "{}") as Partial<Prefs>) };
    return {
      ...p,
      lastRoute: PAGES.includes(p.lastRoute) ? p.lastRoute : base.lastRoute,
      // A theme this build does not have (older or newer app): back to the default.
      lightTheme: LIGHT_THEMES.some((x) => x.id === p.lightTheme) ? p.lightTheme : base.lightTheme,
      darkTheme: DARK_THEMES.some((x) => x.id === p.darkTheme) ? p.darkTheme : base.darkTheme,
    };
  } catch {
    return base;
  }
}

let prefs = load();
const listeners = new Set<() => void>();

export function getPrefs() {
  return prefs;
}

export function setPrefs(patch: Partial<Prefs>) {
  prefs = { ...prefs, ...patch };
  localStorage.setItem(KEY, JSON.stringify(prefs));
  apply();
  for (const l of listeners) l();
}

/** Tests start each case from a clean slate. */
export function resetPrefs() {
  localStorage.removeItem(KEY);
  prefs = load();
  apply();
}

function subscribe(l: () => void) {
  listeners.add(l);
  return () => listeners.delete(l);
}

export function usePrefs() {
  return useSyncExternalStore(subscribe, getPrefs);
}

const dark = typeof matchMedia === "function" ? matchMedia("(prefers-color-scheme: dark)") : undefined;

/** Theme and `<html lang>`; `public/theme.js` runs the same theme rule before first paint. */
export function apply() {
  const isDark = prefs.theme === "dark" || (prefs.theme === "system" && !!dark?.matches);
  document.documentElement.classList.toggle("dark", isDark);
  document.documentElement.dataset.theme = isDark ? prefs.darkTheme : prefs.lightTheme;
  document.documentElement.lang = prefs.lang;
}

dark?.addEventListener?.("change", apply);
