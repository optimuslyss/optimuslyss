import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// Design M3 4.1: every theme of `src/index.css`, checked with the WCAG formula. In `scripts/`
// because Vitest gives an empty string for a stylesheet imported from `src/`.
const css = readFileSync("src/index.css", "utf8");
const themes = readFileSync("src/lib/themes.ts", "utf8");
const ids = [...themes.matchAll(/id: "(\w+)"/g)].map((m) => m[1]);

/** The `oklch(L C H)` tokens of one `[data-theme]` block. */
function tokens(id) {
  const block = css.split(`[data-theme="${id}"] {`)[1]?.split("}")[0] ?? "";
  return Object.fromEntries([...block.matchAll(/--([\w-]+): oklch\(([\d.]+) ([\d.]+) ([\d.]+)\);/g)].map((m) => [m[1], [Number(m[2]), Number(m[3]), Number(m[4])]]));
}

/** WCAG relative luminance of an OKLCH colour, through linear sRGB. */
function luminance([L, C, H]) {
  const h = (H * Math.PI) / 180;
  const [a, b] = [C * Math.cos(h), C * Math.sin(h)];
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  const clip = (x) => Math.min(1, Math.max(0, x));
  return (
    0.2126 * clip(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s) +
    0.7152 * clip(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s) +
    0.0722 * clip(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s)
  );
}

const backgrounds = ["background", "surface", "surface-sunken"];
const texts = ["foreground", "muted-foreground", "primary", "success", "warning", "destructive"];
/** [front, back, minimum]: text 4.5:1, focus ring and field borders 3:1 (design M1 §8). */
const pairs = [
  ...backgrounds.flatMap((b) => texts.map((f) => [f, b, 4.5])),
  ...backgrounds.map((b) => ["ring", b, 3]),
  ["primary-foreground", "primary", 4.5],
  ["primary-foreground", "destructive", 4.5],
  ["primary", "accent-soft", 4.5],
  ["foreground", "accent-soft", 4.5],
  ["muted-foreground", "accent-soft", 4.5],
  ["success", "success-soft", 4.5],
  ["warning", "warning-soft", 4.5],
  ["destructive", "danger-soft", 4.5],
  ["border-strong", "surface", 3],
  ["border-strong", "background", 3],
];

describe("theme contrast", () => {
  it("finds the themes", () => {
    expect(ids).toHaveLength(5);
  });

  it.each(ids)("%s meets WCAG AA on every pair the interface uses", (id) => {
    const t = tokens(id);
    const low = pairs.flatMap(([f, b, min]) => {
      const [front, back] = [t[f], t[b]];
      if (!front || !back) return [`${f} or ${b} missing`];
      const [x, y] = [luminance(front), luminance(back)];
      const ratio = (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
      return ratio < min ? [`${f} on ${b}: ${ratio.toFixed(2)}`] : [];
    });
    expect(low).toEqual([]);
  });
});
