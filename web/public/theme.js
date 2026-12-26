// Theme before first paint, so a dark setup never flashes light (design §11.6).
// A file, not an inline script: the desktop CSP (`default-src 'self'`) blocks inline code.
// Same rule as `apply()` in src/lib/prefs.ts; the ids come from src/lib/themes.ts (a test compares them).
try {
  var p = JSON.parse(localStorage.getItem("oly.prefs") || "{}");
  var dark = p.theme === "dark" || (p.theme !== "light" && matchMedia("(prefers-color-scheme: dark)").matches);
  var known = dark ? ["grafite", "carbono", "noite"] : ["nevoa", "papel"];
  var chosen = dark ? p.darkTheme : p.lightTheme;
  if (dark) document.documentElement.classList.add("dark");
  document.documentElement.dataset.theme = known.indexOf(chosen) >= 0 ? chosen : known[0];
  if (p.lang) document.documentElement.lang = p.lang;
} catch (e) {}
