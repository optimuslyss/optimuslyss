import { readdirSync, readFileSync, statSync } from "node:fs";
import { expect, it } from "vitest";

// Design M3 4.3: one file per id of `src/lib/avatars.ts`, 16 KB each at most, 160 KB together.
it("the built-in avatars are all there and light", () => {
  const ids = [...readFileSync("src/lib/avatars.ts", "utf8").matchAll(/\{ id: "([\w-]+)"/g)].map((m) => `${m[1]}.webp`);
  const files = readdirSync("public/avatars").filter((f) => f.endsWith(".webp"));
  expect(files.sort()).toEqual(ids.sort());
  const sizes = files.map((f) => statSync(`public/avatars/${f}`).size);
  expect(Math.max(...sizes)).toBeLessThanOrEqual(16 * 1024);
  expect(sizes.reduce((a, b) => a + b, 0)).toBeLessThanOrEqual(160 * 1024);
});
