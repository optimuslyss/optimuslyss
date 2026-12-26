// Opens the installed desktop app through the system's WebDriver and checks that it gets past its
// boot: the window renders, and the core answered. Screens accepted: any page of the app, or "create
// a password" where the system has no key vault (CI on Linux). "The app core did not respond" is neither.
//
// Usage: node scripts/desktop-smoke.mjs <app-binary> <screenshot.png> <WebKitWebDriver|msedgedriver>
import { spawn } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";

const [app, shot, driverPath] = process.argv.slice(2);
if (!driverPath) throw new Error("usage: desktop-smoke.mjs <app-binary> <screenshot.png> <driver>");
const READY = '#main[data-region], input[autocomplete="new-password"]';
const PORT = 4445;
const windows = process.platform === "win32";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// The variable is Tauri's switch for letting a driver control the webview (Linux).
const driver = spawn(driverPath, [`--port=${PORT}`, ...(windows ? ["--verbose", "--log-path=driver.log"] : [])], {
  stdio: "inherit",
  env: { ...process.env, TAURI_WEBVIEW_AUTOMATION: "true" },
});
driver.on("error", (e) => {
  console.error("the driver did not start:", e.message);
  process.exit(1);
});

async function wd(method, path, body) {
  const r = await fetch(`http://127.0.0.1:${PORT}${path}`, {
    method,
    headers: { "content-type": "application/json" },
    body: body && JSON.stringify(body),
    signal: AbortSignal.timeout(60_000),
  });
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
  await until("the driver", 15_000, () => wd("GET", "/status"));
  const { identifier } = JSON.parse(readFileSync(new URL("../apps/desktop/tauri.conf.json", import.meta.url), "utf8"));
  const alwaysMatch = windows
    ? // Without the folder where Tauri keeps the webview's data, the driver waits for a port file it never finds.
      { browserName: "webview2", "ms:edgeOptions": { binary: app, webviewOptions: { userDataFolder: `${process.env.LOCALAPPDATA}\\${identifier}` } } }
    : { "webkitgtk:browserOptions": { binary: app, args: [] } };
  const s = await wd("POST", "/session", { capabilities: { alwaysMatch } });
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
