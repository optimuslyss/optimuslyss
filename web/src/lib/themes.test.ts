import { describe, expect, it } from "vitest";
import themeScript from "../../public/theme.js?raw";
import { DARK_THEMES, LIGHT_THEMES } from "./themes";
import { getPrefs, resetPrefs, setPrefs } from "./prefs";

describe("themes", () => {
  /** Runs the first-paint script against the saved preferences, on a clean `<html>`. */
  function firstPaint() {
    document.documentElement.classList.remove("dark");
    delete document.documentElement.dataset.theme;
    new Function(themeScript)();
    return [document.documentElement.dataset.theme, document.documentElement.classList.contains("dark")];
  }

  it("first paint and the app agree on every theme", () => {
    for (const { id } of LIGHT_THEMES) {
      setPrefs({ theme: "light", lightTheme: id });
      expect(document.documentElement.dataset.theme).toBe(id);
      expect(firstPaint()).toEqual([id, false]);
    }
    for (const { id } of DARK_THEMES) {
      setPrefs({ theme: "dark", darkTheme: id });
      expect(document.documentElement.dataset.theme).toBe(id);
      expect(firstPaint()).toEqual([id, true]);
    }
  });

  it("preferences from before the themes, or with an unknown one, use the defaults", () => {
    for (const saved of [{ theme: "dark" }, { theme: "dark", darkTheme: "gone", lightTheme: 3 }]) {
      localStorage.setItem("oly.prefs", JSON.stringify(saved));
      expect(firstPaint()).toEqual(["grafite", true]);
    }
    resetPrefs();
    expect(getPrefs()).toMatchObject({ lightTheme: "nevoa", darkTheme: "grafite" });
  });
});
