import { StrictMode } from "react";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { expect } from "vitest";
import { commands } from "../api/bindings";
import { MockTransport, type MockOptions } from "../api/mock";
import { App } from "../App";
import { resetSession } from "../features/chat/session";
import { resetPrefs, setPrefs } from "../lib/prefs";
import { showNotice } from "../lib/notice";

/** Renders the whole app against a fresh simulated core, with fast timings. */
export function renderApp(options: MockOptions & { route?: string } = {}) {
  const { route = "/chat", ...mockOptions } = options;
  resetPrefs();
  setPrefs({ lang: "pt-BR" }); // jsdom reports en-US; the spec texts are pt-BR
  showNotice(undefined);
  resetSession();
  history.replaceState(null, "", `#${route}`);
  const mock = new MockTransport({ firstDeltaMs: 5, batchMs: [1, 3], stepMs: 5, ...mockOptions });
  const user = userEvent.setup();
  // StrictMode as in main.tsx: effects run twice, so double subscriptions and loads show up here.
  const utils = render(
    <StrictMode>
      <App core={commands(mock)} />
    </StrictMode>,
  );
  return { mock, user, ...utils };
}

/** WCAG 2.1 AA checks axe can run in jsdom (contrast needs real layout, so it is checked in §11.1). */
export async function expectAccessible(node: Element = document.body) {
  const result = await axe.run(node, {
    runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"] },
    rules: { "color-contrast": { enabled: false } },
  });
  expect(result.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`)).toEqual([]);
}

/** Waits for the shell to be past boot (sections visible). */
export async function ready() {
  await screen.findByRole("navigation", { name: /Principal|Main/ });
}

/** Design §16 "Segredo": the key is nowhere but `••••` + 4 characters (DOM, title, URL, storage). */
export function expectNoSecret(secret: string) {
  const html = document.documentElement.outerHTML;
  expect(html.includes(secret)).toBe(false);
  expect(html.includes(secret.slice(0, -4))).toBe(false);
  expect(document.title.includes(secret)).toBe(false);
  expect(location.href.includes(secret)).toBe(false);
  for (const store of [localStorage, sessionStorage]) {
    for (let i = 0; i < store.length; i++) expect(store.getItem(store.key(i) ?? "")?.includes(secret)).toBe(false);
  }
}
