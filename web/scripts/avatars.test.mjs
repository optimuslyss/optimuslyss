import { readdirSync, readFileSync, statSync } from "node:fs";
import { expect, it } from "vitest";

// Design M3 4.3: one file per id of `src/lib/avatars.ts`, 8 KB each at most, 80 KB together.
it("the built-in avatars are all there and light", () => {
  const ids = [...readFileSync("src/lib/avatars.ts", "utf8").matchAll(/\{ id: "([\w-]+)"/g)].map((m) => `${m[1]}.webp`);
  const files = readdirSync("public/avatars").filter((f) => f.endsWith(".webp"));
  expect(files.sort()).toEqual(ids.sort());
  const sizes = files.map((f) => statSync(`public/avatars/${f}`).size);
  expect(Math.max(...sizes)).toBeLessThanOrEqual(8 * 1024);
  expect(sizes.reduce((a, b) => a + b, 0)).toBeLessThanOrEqual(80 * 1024);
});

it("every glance of the bot eyes has its direction in index.css", () => {
  const glances = Number(/GLANCES = (\d+)/.exec(readFileSync("src/components/bot-eyes.tsx", "utf8"))?.[1]);
  const looks = [...readFileSync("src/index.css", "utf8").matchAll(/data-look="(\d+)"\] \.bot-pupil/g)].map((m) => Number(m[1]));
  expect(glances).toBeGreaterThan(0);
  expect(looks).toEqual(Array.from({ length: glances }, (_, i) => i));
});
