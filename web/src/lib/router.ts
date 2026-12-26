import { useSyncExternalStore } from "react";
import { setPrefs } from "./prefs";

/**
 * Hash routes of design M1 §4.2 and M2 §4.1. shortcut: a small hash router instead of TanStack
 * Router (ADR-02) to keep the idle memory down; upgrade when a screen needs loaders or typed params.
 * `q` is the query after `?` (audit filters, "Liberar esta pasta…"), so links land filtered.
 */
export const AGENT_TABS = ["profile", "instructions", "memory", "permissions", "mcp", "activity"] as const;
export type AgentTab = (typeof AGENT_TABS)[number];

export type Route =
  | { page: "chat"; id?: string }
  | { page: "agents"; id?: string; tab?: AgentTab; q?: string }
  | { page: "providers"; id?: string }
  | { page: "mcp"; id?: string }
  | { page: "costs" }
  | { page: "settings"; section?: "models" | "audit"; q?: string };

export function parseRoute(hash: string): Route {
  let page: string | undefined;
  let id: string | undefined;
  let tab: string | undefined;
  const [path = "", q] = hash.replace(/^#\/?/, "").split("?");
  try {
    [page, id, tab] = path.split("/").map(decodeURIComponent);
  } catch {
    return { page: "chat" }; // malformed percent-encoding
  }
  const query = q || undefined;
  if (page === "providers" || page === "mcp") return { page, id: id || undefined };
  if (page === "agents") {
    const t = AGENT_TABS.find((x) => x === tab);
    return { page, id: id || undefined, tab: t, q: query };
  }
  if (page === "settings") return id === "audit" ? { page, section: id, q: query } : id === "models" ? { page, section: id } : { page };
  if (page === "costs") return { page };
  return { page: "chat", id: id || undefined };
}

export function routePath(r: Route) {
  const parts: string[] = [r.page];
  if (r.page === "settings" && r.section) parts.push(r.section);
  else if ("id" in r && r.id) parts.push(encodeURIComponent(r.id));
  if (r.page === "agents" && r.id && r.tab) parts.push(r.tab);
  const q = "q" in r && r.q ? `?${r.q}` : "";
  return `/${parts.join("/")}${q}`;
}

function subscribe(cb: () => void) {
  addEventListener("hashchange", cb);
  return () => removeEventListener("hashchange", cb);
}

export function useRoute(): Route {
  return parseRoute(useSyncExternalStore(subscribe, () => location.hash));
}

let blocker: ((hash: string) => boolean) | undefined;

/** A screen with unsaved changes holds navigation (design M2 5.12): `fn` returns true to stop it and ask. */
export function blockNavigation(fn: ((hash: string) => boolean) | undefined) {
  blocker = fn;
}

export function navigate(r: Route, replace = false) {
  const path = routePath(r);
  if (blocker?.(`#${path}`)) return;
  setPrefs({ lastRoute: `/${r.page}` });
  if (replace) {
    history.replaceState(null, "", `#${path}`);
    dispatchEvent(new HashChangeEvent("hashchange"));
  } else {
    location.hash = path;
  }
}
