// Opens the installed desktop app through tauri-driver and checks that it gets past its boot: the
// window renders, and the core answered. Screens accepted: the app, or "create a password" where the
// system has no key vault (CI on Linux). "O núcleo do app não respondeu" has neither, so it fails.
//
// Usage: node scripts/desktop-smoke.mjs <app-binary> <screenshot.png> [native-driver]
// Needs tauri-driver in PATH, and WebKitWebDriver (Linux) or msedgedriver (Windows).
import { spawn } from "node:child_process";
import { writeFileSync } from "node:fs";

const [app, shot, native] = process.argv.slice(2);
if (!app || !shot) throw new Error("usage: desktop-smoke.mjs <app-binary> <screenshot.png> [native-driver]");
const READY = 'nav a[href="#/providers"], input[autocomplete="new-password"]';
const BASE = "http://127.0.0.1:4444";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const driver = spawn("tauri-driver", native ? ["--native-driver", native] : [], { stdio: "inherit" });
driver.on("error", (e) => {
  console.error("tauri-driver did not start:", e.message);
  process.exit(1);
});

async function wd(method, path, body) {
  const r = await fetch(BASE + path, { method, headers: { "content-type": "application/json" }, body: body && JSON.stringify(body), signal: AbortSignal.timeout(60_000) });
  const { value } = await r.json();
  if (!r.ok) throw new Error(`${method} ${path}: ${value?.error} ${value?.message}`);
  return value;
}

/** Tries until `run` gives something, or fails with the last reason. */
async function until(what, ms, run) {
  const end = Date.now() + ms;
  let why;
  while (Date.now() < end) {
    try {
      const got = await run();
      if (got) return got;
    } catch (e) {
      why = e;
    }
    await sleep(500);
  }
  throw new Error(`${what}: not in ${ms / 1000} s${why ? ` (${why.message})` : ""}`);
}

let session;
try {
  await until("tauri-driver", 15_000, () => wd("GET", "/status"));
  const s = await wd("POST", "/session", { capabilities: { alwaysMatch: { "tauri:options": { application: app } } } });
  session = `/session/${s.sessionId}`;
  try {
    await until("the first screen", 45_000, async () => (await wd("POST", `${session}/elements`, { using: "css selector", value: READY })).length > 0);
  } finally {
    writeFileSync(shot, Buffer.from(await wd("GET", `${session}/screenshot`), "base64"));
    console.log("on screen:", await wd("POST", `${session}/execute/sync`, { script: "return document.body.innerText.slice(0, 300)", args: [] }));
  }
  console.log("ok: the app opened");
} catch (e) {
  console.error("FAILED:", e.message);
  process.exitCode = 1;
} finally {
  if (session) await wd("DELETE", session).catch(() => {});
  driver.kill();
}
