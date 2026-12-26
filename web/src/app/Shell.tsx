import { lazy, Suspense, useEffect, useRef, useState, type ReactNode } from "react";
import { Blocks, Coins, MessagesSquare, PlugZap, Settings, SquareUser, TriangleAlert } from "lucide-react";
import { useCore, useCoreEvent } from "../core/core";
import { useT, type MessageKey } from "../i18n";
import { navigate, useRoute, type Route } from "../lib/router";
import { cn } from "../lib/utils";
import { Logo } from "../components/logo";
import { Button } from "../components/ui/button";
import { Dialog } from "../components/ui/dialog";
import { Skeleton, useAnnouncer } from "../components/ui/misc";
import { setTitlePending, ShellCtx, useTitle } from "./shell-context";
import { VaultScreen } from "./VaultScreen";
import { panelClass } from "./layout";
import { LocalAddressDialog } from "../features/providers/LocalAddressDialog";
import { ChatPage } from "../features/chat/ChatPage";
import { agentOf, approvalTitle, focusApproval } from "../features/chat/ApprovalCard";
import { nextView } from "../features/chat/session";

// Chat is the landing screen; the rest loads on first use (route chunks).
const ProvidersPage = lazy(() => import("../features/providers/ProvidersPage").then((m) => ({ default: m.ProvidersPage })));
const CostsPage = lazy(() => import("../features/costs/CostsPage").then((m) => ({ default: m.CostsPage })));
const SettingsPage = lazy(() => import("../features/settings/SettingsPage").then((m) => ({ default: m.SettingsPage })));
const AgentsPage = lazy(() => import("../features/agents/AgentsPage").then((m) => ({ default: m.AgentsPage })));
const McpPage = lazy(() => import("../features/mcp/McpPage").then((m) => ({ default: m.McpPage })));
const AuditSettingsPage = lazy(() => import("../features/audit/AuditSettingsPage").then((m) => ({ default: m.AuditSettingsPage })));
const AddProviderDialog = lazy(() => import("../features/providers/AddProviderDialog").then((m) => ({ default: m.AddProviderDialog })));

/** Moves focus to the next (or previous) landmark marked `data-region` (F6, design §4.4). */
export function cycleRegion(back: boolean) {
  const regions = [...document.querySelectorAll<HTMLElement>("[data-region]")];
  if (!regions.length) return;
  const at = regions.findIndex((r) => r.contains(document.activeElement));
  const next = regions[(at + (back ? -1 : 1) + regions.length) % regions.length];
  if (!next) return;
  const target = next.querySelector<HTMLElement>("[aria-current='page'], textarea, input, button, a[href], [tabindex='0']") ?? next;
  if (target === next) next.tabIndex = -1;
  target.focus();
}

export function Shell() {
  const core = useCore();
  const t = useT();
  const [add, setAdd] = useState<{ open: boolean; providerId?: string; loaded?: boolean }>({ open: false });
  const [local, setLocal] = useState(false);
  const [shortcuts, setShortcuts] = useState(false);
  const assertive = useRef<HTMLDivElement>(null);
  const [politeRef, announce] = useAnnouncer();
  const pendingRef = useRef(core.pending);
  useEffect(() => {
    pendingRef.current = core.pending;
    setTitlePending(core.pending.length);
  }, [core.pending]);

  // The app's only assertive region (design 5.8): a new approval request, once; focus stays put.
  useCoreEvent((e) => {
    const d = e.data;
    if (d.kind === "approval_requested") {
      const agent = agentOf(core.agents, d.agent_id)?.name ?? "";
      const el = assertive.current;
      if (!el) return;
      el.textContent = "";
      setTimeout(() => (el.textContent = t("a11y.approval.requested", { agent, title: approvalTitle(t, d, agent) })), 50);
    } else if (d.kind === "approval_decided" && d.status === "expired") announce(t("a11y.approval.expired"));
  });

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const ctrl = e.ctrlKey || e.metaKey;
      if (ctrl && e.key.toLowerCase() === "n") {
        // Ctrl+Shift+N: a new chat with the agent picker open (design §7).
        e.preventDefault();
        if (e.shiftKey) nextView.pickAgent = true;
        navigate({ page: "chat" });
        // Already on a new chat: no remount, so the open view is told directly.
        if (e.shiftKey) dispatchEvent(new Event("oly-pick-agent"));
        if (!e.shiftKey) setTimeout(() => document.getElementById("composer")?.focus(), 0);
      } else if (ctrl && e.shiftKey && e.key.toLowerCase() === "a") {
        // The oldest pending approval, from any screen: open its chat and focus the card's title.
        const oldest = pendingRef.current[0];
        if (!oldest?.thread_id) return;
        e.preventDefault();
        nextView.approvalId = oldest.id;
        navigate({ page: "chat", id: oldest.thread_id });
        if (focusApproval(oldest.id)) delete nextView.approvalId;
        else dispatchEvent(new Event("oly-focus-approval"));
      } else if (ctrl && e.key === ",") {
        e.preventDefault();
        navigate({ page: "settings" });
      } else if (ctrl && e.key === "/") {
        e.preventDefault();
        setShortcuts(true);
      } else if (e.key === "F6") {
        e.preventDefault();
        cycleRegion(e.shiftKey);
      }
    };
    addEventListener("keydown", onKey);
    return () => removeEventListener("keydown", onKey);
  }, []);

  if (core.boot.phase === "failed") return <BootFailed code={core.boot.code} />;
  if (core.boot.phase === "connecting" || !core.vault) return <BootSkeleton />;
  if (core.vault.state !== "unlocked" && core.vault.state !== "key_lost") return <VaultScreen vault={core.vault} />;

  return (
    <ShellCtx.Provider
      value={{
        openAddProvider: (providerId) => setAdd({ open: true, providerId, loaded: true }),
        openLocalAddress: () => setLocal(true),
        openShortcuts: () => setShortcuts(true),
      }}
    >
      <a
        href="#composer"
        onClick={(e) => {
          e.preventDefault();
          (document.getElementById("composer") ?? document.getElementById("main"))?.focus();
        }}
        className="sr-only z-50 rounded-md bg-surface px-3 py-2 focus:not-sr-only focus:fixed focus:left-2 focus:top-2"
      >
        {t("app.skip")}
      </a>
      <div className="flex h-full bg-sunken">
        <Rail />
        {!core.providers ? <ContentSkeleton /> : <Page />}
      </div>
      {add.loaded && (
        <Suspense>
          <AddProviderDialog open={add.open} providerId={add.providerId} onOpenChange={(open) => setAdd((a) => ({ ...a, open }))} />
        </Suspense>
      )}
      <LocalAddressDialog open={local} onOpenChange={setLocal} />
      <ShortcutsDialog open={shortcuts} onOpenChange={setShortcuts} />
      <div ref={assertive} aria-live="assertive" aria-atomic="true" className="sr-only" />
      <div ref={politeRef} role="status" className="sr-only" />
    </ShellCtx.Provider>
  );
}

function Page() {
  const route = useRoute();
  if (route.page === "chat") return <ChatPage id={route.id} />;
  return (
    <Suspense fallback={<ContentSkeleton />}>
      {route.page === "providers" ? (
        <ProvidersPage id={route.id} />
      ) : route.page === "agents" ? (
        <AgentsPage id={route.id} tab={route.tab} q={route.q} />
      ) : route.page === "mcp" ? (
        <McpPage id={route.id} />
      ) : route.page === "costs" ? (
        <CostsPage />
      ) : route.section === "audit" ? (
        <AuditSettingsPage q={route.q} />
      ) : (
        <SettingsPage />
      )}
    </Suspense>
  );
}

const railItems: { route: Route; icon: typeof MessagesSquare; label: "nav.chat" | "nav.agents" | "nav.providers" | "nav.mcp" | "nav.costs" | "nav.settings" }[] = [
  { route: { page: "chat" }, icon: MessagesSquare, label: "nav.chat" },
  { route: { page: "agents" }, icon: SquareUser, label: "nav.agents" },
  { route: { page: "providers" }, icon: PlugZap, label: "nav.providers" },
  { route: { page: "mcp" }, icon: Blocks, label: "nav.mcp" },
  { route: { page: "costs" }, icon: Coins, label: "nav.costs" },
  { route: { page: "settings" }, icon: Settings, label: "nav.settings" },
];

function Rail() {
  const t = useT();
  const route = useRoute();
  const pending = useCore().pending.length;
  const item = ({ route: r, icon: Icon, label }: (typeof railItems)[number]) => {
    const active = route.page === r.page;
    const badge = label === "nav.chat" && pending > 0;
    return (
      <li key={label}>
        <a
          href={`#/${r.page}`}
          aria-current={active ? "page" : undefined}
          className={cn(
            "relative flex w-15 flex-col items-center gap-1 rounded-md py-2 text-xs text-muted hover:bg-background",
            active && "bg-accent-soft text-primary hover:bg-accent-soft",
          )}
        >
          <Icon aria-hidden className="size-5" />
          {/* Pending approvals (design 4.1): a number on the icon; the name says it in words. */}
          {badge && (
            <span aria-hidden className="tabular absolute right-3 top-1 flex h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1 text-xs leading-none text-primary-foreground">
              {pending}
            </span>
          )}
          {/* The visible text is the name (no aria-label to disagree with it, WCAG 2.5.3); soft hyphens
              only break words wider than the rail. Under 720 px it stays for screen readers only. */}
          <span aria-hidden={badge || undefined} className="max-w-full text-center leading-tight max-[719px]:sr-only">
            {t(`${label}.rail`)}
          </span>
          {badge && <span className="sr-only">{t("nav.chat.pending", { count: pending })}</span>}
        </a>
      </li>
    );
  };
  return (
    <nav aria-label={t("nav.main")} data-region className="flex w-rail shrink-0 flex-col items-center border-r border-border py-2">
      {/* Slot for the instance picker (SRV-02, M7); just the app mark in M1. */}
      <div aria-hidden className="mb-2 flex h-10 items-center">
        <Logo className="size-7" />
      </div>
      <ul className="flex flex-col gap-1">{railItems.slice(0, 2).map(item)}</ul>
      <ul className="mt-auto flex flex-col gap-1">{railItems.slice(2).map(item)}</ul>
    </nav>
  );
}

function BootSkeleton() {
  const t = useT();
  useTitle(t("app.boot.connecting"));
  return (
    <div className="flex h-full bg-sunken">
      <div role="status" className="sr-only">
        {t("app.boot.connecting")}
      </div>
      <div className="w-rail shrink-0 border-r border-border" />
      <ContentSkeleton />
    </div>
  );
}

function ContentSkeleton() {
  return (
    <>
      <div className="flex w-list shrink-0 flex-col gap-3 p-4 max-[1099px]:hidden">
        {Array.from({ length: 6 }, (_, i) => (
          <Skeleton key={i} className="h-5" />
        ))}
      </div>
      <div className={cn(panelClass, "gap-4 p-8 max-[1099px]:ml-2")}>
        <Skeleton className="h-6 w-1/3" />
        <Skeleton className="h-24 w-2/3" />
      </div>
    </>
  );
}

function BootFailed({ code }: { code: string }) {
  const t = useT();
  const { start } = useCore();
  useTitle(t("app.boot.failed.title"));
  return (
    <main id="main" className="flex h-full items-center justify-center p-6">
      <section className="flex max-w-md flex-col items-start gap-3">
        <TriangleAlert aria-hidden className="size-6 text-destructive" />
        <h1 className="text-xl font-semibold">{t("app.boot.failed.title")}</h1>
        <p className="text-muted">{t("app.boot.failed.body")}</p>
        <Button variant="primary" autoFocus onClick={start}>
          {t("app.boot.failed.retry")}
        </Button>
        <p className="select-text text-xs text-muted">{t("app.boot.failed.code", { code })}</p>
      </section>
    </main>
  );
}

const SHORTCUTS: [string, MessageKey][] = [
  ["Ctrl+N", "shortcuts.newChat"],
  ["Ctrl+Shift+N", "shortcuts.newChatAgent"],
  ["Ctrl+Shift+A", "shortcuts.approval"],
  ["Ctrl+S", "shortcuts.save"],
  ["Ctrl+Shift+P", "shortcuts.preview"],
  ["Ctrl+F", "shortcuts.search"],
  ["Ctrl+Enter / Esc", "shortcuts.inlineSave"],
  ["← / →, Home / End", "shortcuts.tabs"],
  ["↑ / ↓", "shortcuts.items"],
  ["Ctrl+,", "shortcuts.settings"],
  ["Ctrl+/", "shortcuts.help"],
  ["F6 / Shift+F6", "shortcuts.regions"],
  ["Enter", "shortcuts.send"],
  ["Shift+Enter", "shortcuts.newline"],
  ["Esc", "shortcuts.stop"],
  ["Ctrl+Shift+M", "shortcuts.model"],
  ["Alt+↑ / Alt+↓", "shortcuts.prevNext"],
  ["F2", "shortcuts.rename"],
  ["Delete", "shortcuts.delete"],
  ["Ctrl + / - / 0", "shortcuts.zoom"],
];

function ShortcutsDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }): ReactNode {
  const t = useT();
  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={t("shortcuts.title")}>
      <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2">
        {SHORTCUTS.map(([keys, label]) => (
          <div key={label} className="contents">
            <dt>
              <kbd className="rounded-sm border border-border bg-sunken px-1 font-mono text-sm">{keys}</kbd>
            </dt>
            <dd>{t(label)}</dd>
          </div>
        ))}
      </dl>
    </Dialog>
  );
}
