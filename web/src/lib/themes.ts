/**
 * The colour themes (design M3 4.1). The tokens of each one are a `[data-theme]` block in
 * `index.css`; `public/theme.js` repeats the ids, because it runs before any module.
 */
export const LIGHT_THEMES = [
  { id: "nevoa", pt: "Névoa", en: "Mist" },
  { id: "papel", pt: "Papel", en: "Paper" },
] as const;
export const DARK_THEMES = [
  { id: "grafite", pt: "Grafite", en: "Graphite" },
  { id: "carbono", pt: "Carbono", en: "Carbon" },
  { id: "noite", pt: "Noite", en: "Night" },
] as const;

export type LightTheme = (typeof LIGHT_THEMES)[number]["id"];
export type DarkTheme = (typeof DARK_THEMES)[number]["id"];
