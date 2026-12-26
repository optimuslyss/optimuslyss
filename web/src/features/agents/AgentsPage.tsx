import "../../i18n/studio";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import * as Menu from "@radix-ui/react-dropdown-menu";
import * as A from "@radix-ui/react-alert-dialog";
import { Ellipsis, Plus, ShieldHalf, ShieldOff } from "lucide-react";
import type { Agent, AgentGrants } from "../../api/bindings";
import { asApiError, findModel, sortAgents, useCore } from "../../core/core";
import { errorText, useT } from "../../i18n";
import { fold } from "../../lib/avatars";
import { arrowNav } from "../../lib/keys";
import { usePrefs } from "../../lib/prefs";
import { AGENT_TABS, blockNavigation, navigate, routePath, type AgentTab } from "../../lib/router";
import { cn } from "../../lib/utils";
import { ContentHeader, ListHeader, ListLayout } from "../../app/layout";
import { useTitle } from "../../app/shell-context";
import { Button } from "../../components/ui/button";
import { ConfirmDialog } from "../../components/ui/dialog";
import { Input } from "../../components/ui/field";
import { Badge, Banner, IconButton, menuItemClass, popoverClass, Skeleton, useAnnouncer } from "../../components/ui/misc";
import { TabPanel, Tabs } from "../../components/ui/tabs";
import { AgentAvatar } from "../../components/agent-avatar";
import { startChatWithAgent } from "../chat/session";
import { AuditView } from "../audit/AuditView";
import { NewAgentDialog } from "./NewAgentDialog";
import { ProfileTab } from "./ProfileTab";
import { InstructionsTab } from "./InstructionsTab";
import { MemoryTab } from "./MemoryTab";
import { PermissionsTab } from "./PermissionsTab";
import { AgentMcpTab } from "./AgentMcpTab";

/** The search field appears from 8 agents on; below that it does not help (design 5.1). */
const SEARCH_FROM = 8;

/** What an editable tab tells the page, so leaving it with changes asks first (design 5.12). */
export type Guard = { dirty: boolean; what: "profile" | "instructions"; save: () => Promise<boolean>; discard: () => void };
export type GuardRef = { current: Guard | null };

export function AgentsPage({ id, tab, q }: { id?: string; tab?: AgentTab; q?: string }) {
  const t = useT();
  const { lang } = usePrefs();
  const core = useCore();
  const [creating, setCreating] = useState(false);
  const [pageStatus, announcePage] = useAnnouncer();
  const agents = core.agents;
  const selected = agents?.find((a) => a.id === id);
  const sorted = sortAgents(agents?.filter((a) => !a.archived_at) ?? [], lang);
  useTitle(selected?.name ?? t("agents.title"));

  // `/agents` alone opens the first agent of the list (design 5.1).
  useEffect(() => {
    if (!id && sorted[0]) navigate({ page: "agents", id: sorted[0].id }, true);
  }, [id, sorted]);

  return (
    <ListLayout list={<AgentList active={id} onNew={() => setCreating(true)} />} listTitle={t("agents.title")}>
      <ContentHeader />
      <main id="main" tabIndex={-1} data-region className="flex min-h-0 flex-1 flex-col overflow-y-auto">
        {core.agentsError && (
          <div className="p-6">
            <Banner tone="danger" actions={<Button size="sm" onClick={() => void core.reloadAgents()}>{t("common.retry")}</Button>}>
              {errorText(t, core.agentsError)}
            </Banner>
          </div>
        )}
        {selected ? <AgentDetail key={selected.id} agent={selected} tab={tab ?? "profile"} q={q} /> : !agents && !core.agentsError ? <DetailSkeleton /> : null}
      </main>
      <NewAgentDialog open={creating} onOpenChange={setCreating} onCreated={(name) => announcePage(t("a11y.agents.created", { name }))} />
      <div ref={pageStatus} role="status" className="sr-only" />
    </ListLayout>
  );
}

function AgentList({ active, onNew }: { active?: string; onNew: () => void }) {
  const t = useT();
  const { lang } = usePrefs();
  const core = useCore();
  const [query, setQuery] = useState("");
  const all = core.agents;
  const live = sortAgents(all?.filter((a) => !a.archived_at) ?? [], lang);
  const archived = sortAgents(all?.filter((a) => a.archived_at) ?? [], lang);
  const q = fold(query.trim());
  const shown = q ? live.filter((a) => fold(`${a.name} ${a.role ?? ""}`).includes(q)) : live;
  const tabbable = shown.some((a) => a.id === active) ? active : shown[0]?.id;

  const item = (a: Agent) => (
    <li key={a.id}>
      <a
        data-item
        href={`#${routePath({ page: "agents", id: a.id })}`}
        aria-current={a.id === active ? "page" : undefined}
        tabIndex={a.id === tabbable || (a.archived_at && a.id === active) ? 0 : -1}
        className={cn("flex items-center gap-2 rounded-md px-2 py-1.5 hover:bg-background", a.id === active && "bg-accent-soft hover:bg-accent-soft", a.archived_at && "text-muted")}
      >
        <AgentAvatar agent={a} size={32} mood={a.pending_approvals > 0 ? "waiting" : "idle"} />
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="truncate font-medium">
            {a.name}
            {a.archived_at && <span className="sr-only">, {t("common.archived")}</span>}
          </span>
          {a.role && <span className="truncate text-xs text-muted">{a.role}</span>}
        </span>
        {a.pending_approvals > 0 && (
          <>
            <span aria-hidden className="size-2 shrink-0 rounded-full bg-primary" />
            <span className="sr-only">{t("chat.list.pending")}</span>
          </>
        )}
      </a>
    </li>
  );

  return (
    <nav aria-label={t("agents.title")} data-region className="flex min-h-0 flex-1 flex-col">
      <ListHeader title={t("agents.title")}>
        <IconButton label={t("agents.list.new")} onClick={onNew} data-close-list>
          <Plus aria-hidden />
        </IconButton>
      </ListHeader>
      {live.length >= SEARCH_FROM && (
        <div className="px-2 pt-2">
          <Input type="search" aria-label={t("agents.list.search")} placeholder={t("agents.list.search")} value={query} onChange={(e) => setQuery(e.target.value)} />
          <p role="status" className="sr-only">
            {q ? t("agents.list.found", { count: shown.length }) : ""}
          </p>
        </div>
      )}
      <div className="flex-1 overflow-y-auto p-2" onKeyDown={arrowNav}>
        {!all && !core.agentsError && (
          <div className="flex flex-col gap-3 p-2">
            <span role="status" className="sr-only">
              {t("agents.list.loading")}
            </span>
            {Array.from({ length: 4 }, (_, i) => (
              <div key={i} className="flex items-center gap-2">
                <Skeleton className="size-8 rounded-full" />
                <div className="flex flex-1 flex-col gap-1">
                  <Skeleton className="h-3 w-2/3" />
                  <Skeleton className="h-3 w-1/3" />
                </div>
              </div>
            ))}
          </div>
        )}
        {q && !shown.length && <p className="p-2 text-center text-muted">{t("agents.list.noMatch", { query: query.trim() })}</p>}
        <ul>{shown.map(item)}</ul>
        {archived.length > 0 && (
          <details className="mt-3" open={archived.some((a) => a.id === active) || undefined}>
            <summary className="cursor-pointer px-2 py-1 text-sm text-muted">{t("agents.list.archived", { count: archived.length })}</summary>
            <ul className="mt-1">{archived.map(item)}</ul>
          </details>
        )}
      </div>
    </nav>
  );
}

function DetailSkeleton() {
  return (
    <div className="flex flex-col gap-4 p-6">
      <div className="flex items-center gap-3">
        <Skeleton className="size-10" />
        <Skeleton className="h-6 w-48" />
      </div>
      <Skeleton className="h-8 w-full" />
      <Skeleton className="h-40 w-full" />
    </div>
  );
}

function AgentDetail({ agent, tab, q }: { agent: Agent; tab: AgentTab; q?: string }) {
  const t = useT();
  const core = useCore();
  const name = findModel(core, agent.model)?.model?.label ?? agent.model?.model_id;
  const [grants, setGrants] = useState<AgentGrants>();
  const [archiving, setArchiving] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ReturnType<typeof asApiError>>();
  const [dirty, setDirty] = useState<Partial<Record<AgentTab, boolean>>>({});
  const [leaving, setLeaving] = useState<string>();
  const guard = useRef<Guard | null>(null);
  const [skipped, setSkipped] = useState(() => grantsSkipped.delete(agent.id));
  const [statusRef, announce] = useAnnouncer();
  const archived = !!agent.archived_at;
  const lastActive = (core.agents ?? []).filter((a) => !a.archived_at).length <= 1;
  const running = core.threads?.some((th) => th.busy && th.agent_id === agent.id);

  const loadGrants = useCallback(() => core.api.agentGrantsGet({ agent_id: agent.id }).then(setGrants, () => {}), [core.api, agent.id]);
  useEffect(() => {
    void loadGrants();
  }, [loadGrants]);

  const onGuard = useCallback((g: Guard | null) => {
    guard.current = g;
    setDirty(g ? { [g.what]: g.dirty } : {});
  }, []);

  // Leaving with unsaved changes (another tab, agent or module, design 5.12): `navigate()` and in-app
  // links are held and the dialog asks; the browser's Back restores the hash; closing the window asks
  // the browser's way.
  useEffect(() => {
    const hold = (hash: string) => {
      if (!guard.current?.dirty || hash === location.hash) return false;
      setLeaving(hash);
      return true;
    };
    const onClick = (e: MouseEvent) => {
      const href = (e.target as Element | null)?.closest?.("a[href^='#/']")?.getAttribute("href");
      if (href && hold(href)) e.preventDefault();
    };
    blockNavigation(hold);
    document.addEventListener("click", onClick, true);
    let current = location.hash;
    // On capture, before the router's own listener: once it hears of the change, this page and the text in it are gone.
    const onHash = (e: HashChangeEvent) => {
      if (guard.current?.dirty && location.hash !== current) {
        const target = location.hash;
        e.stopImmediatePropagation();
        history.pushState(null, "", current); // the entry Back went to stays, so Back works again
        setLeaving(target);
      } else current = location.hash;
    };
    const onUnload = (e: BeforeUnloadEvent) => {
      if (guard.current?.dirty) e.preventDefault();
    };
    addEventListener("hashchange", onHash, true);
    addEventListener("beforeunload", onUnload);
    return () => {
      blockNavigation(undefined);
      document.removeEventListener("click", onClick, true);
      removeEventListener("hashchange", onHash, true);
      removeEventListener("beforeunload", onUnload);
    };
  }, []);

  const go = (target: string) => {
    setLeaving(undefined);
    if (guard.current) guard.current.dirty = false;
    location.hash = target;
  };

  async function act(run: () => Promise<unknown>, done?: string) {
    setError(undefined);
    setBusy(true);
    try {
      await run();
      if (done) announce(done);
    } catch (e) {
      setError(asApiError(e));
    } finally {
      setBusy(false);
    }
  }

  const duplicate = () =>
    act(async () => {
      const r = await core.api.agentDuplicate({ agent_id: agent.id });
      await core.reloadAgents();
      if (r.grants_skipped) grantsSkipped.add(r.agent.id);
      navigate({ page: "agents", id: r.agent.id, tab: "profile", q: "rename=1" });
    }, t("a11y.agents.duplicated", { name: agent.name }));

  const archive = () =>
    act(async () => {
      await core.api.agentArchive({ agent_id: agent.id });
      setArchiving(false);
      await core.reloadAgents();
    }, t("a11y.agents.archived", { name: agent.name }));

  const unarchive = () =>
    act(async () => {
      await core.api.agentUnarchive({ agent_id: agent.id });
      await core.reloadAgents();
    }, t("a11y.agents.unarchived", { name: agent.name }));

  // The isolation seal next to the role, only with commands on and below `full` (design 5.7.4).
  const seal = grants?.exec.enabled && grants.isolation.level !== "full" ? grants.isolation.level : undefined;
  const tabs = AGENT_TABS.map((id) => ({ id, label: t(`agents.tab.${id}`), dirty: dirty[id] }));
  const base = `agent-${agent.id}`;

  const panel: Record<AgentTab, ReactNode> = {
    profile: <ProfileTab agent={agent} onGuard={onGuard} announce={announce} rename={q === "rename=1"} />,
    instructions: <InstructionsTab agent={agent} onGuard={onGuard} announce={announce} />,
    memory: <MemoryTab agent={agent} announce={announce} />,
    permissions: <PermissionsTab agent={agent} grants={grants} onGrants={setGrants} reload={loadGrants} announce={announce} q={q} />,
    mcp: <AgentMcpTab agent={agent} announce={announce} />,
    activity: <AuditView agentId={agent.id} q={q} onQuery={(next) => navigate({ page: "agents", id: agent.id, tab: "activity", q: next }, true)} />,
  };

  return (
    <div className="flex flex-col">
      <div className="flex flex-wrap items-start gap-3 px-6 pt-5">
        <AgentAvatar agent={agent} size={40} />
        <div className="flex min-w-0 flex-1 flex-col">
          <h1 className="flex items-center gap-2 text-xl font-semibold">
            <span className="truncate">{agent.name}</span>
            {archived && <Badge>{t("agents.archivedBadge")}</Badge>}
          </h1>
          <p className="flex flex-wrap items-center gap-x-1 text-sm text-muted">
            {[agent.role, name].filter(Boolean).join(" · ")}
            {seal && (
              <span className="inline-flex items-center gap-1 text-warning">
                {agent.role || name ? " · " : ""}
                {seal === "partial" ? <ShieldHalf aria-hidden className="size-4" /> : <ShieldOff aria-hidden className="size-4" />}
                {t(seal === "partial" ? "agents.isolation.partial" : "agents.isolation.none")}
              </span>
            )}
          </p>
        </div>
        {archived ? (
          <Button variant="primary" loading={busy} onClick={() => void unarchive()}>
            {t("agents.menu.unarchive")}
          </Button>
        ) : (
          <Button variant="primary" onClick={() => startChatWithAgent(agent.id)}>
            {t("agents.newChat")}
          </Button>
        )}
        <Menu.Root>
          <Menu.Trigger asChild>
            <IconButton label={t("agents.menu.label", { name: agent.name })}>
              <Ellipsis aria-hidden />
            </IconButton>
          </Menu.Trigger>
          <Menu.Portal>
            <Menu.Content align="end" className={popoverClass}>
              <Menu.Item className={menuItemClass} onSelect={() => void duplicate()}>
                {t("agents.menu.duplicate")}
              </Menu.Item>
              {archived ? (
                <Menu.Item className={menuItemClass} onSelect={() => void unarchive()}>
                  {t("agents.menu.unarchive")}
                </Menu.Item>
              ) : (
                <Menu.Item className={menuItemClass} disabled={lastActive} onSelect={() => setArchiving(true)}>
                  <span className="flex flex-col">
                    {t("agents.menu.archive")}
                    {lastActive && <span className="text-xs text-muted">{t("agents.archive.last")}</span>}
                  </span>
                </Menu.Item>
              )}
              <Menu.Item className={menuItemClass} onSelect={() => void act(() => core.api.appRevealFolder({ path: agent.workdir }))}>
                {t("agents.menu.reveal")}
              </Menu.Item>
            </Menu.Content>
          </Menu.Portal>
        </Menu.Root>
      </div>
      <div className="flex flex-col gap-2 px-6 pt-3">
        {skipped && (
          <Banner tone="info" onDismiss={() => setSkipped(false)}>
            {t("agents.duplicate.grantsSkipped")}
          </Banner>
        )}
        {error && <Banner tone="danger">{errorText(t, error, { agent: agent.name })}</Banner>}
      </div>
      <div className="sticky top-0 z-10 mt-3 bg-background px-6">
        <Tabs
          base={base}
          label={t("agents.tabs.label", { name: agent.name })}
          items={tabs}
          value={tab}
          dirtyLabel={t("agents.unsaved")}
          onSelect={(next) => navigate({ page: "agents", id: agent.id, tab: next })}
        />
      </div>
      <TabPanel base={base} id={tab} className="mx-auto w-full max-w-content px-6 py-5 outline-none">
        {panel[tab]}
      </TabPanel>
      <ConfirmDialog
        open={archiving}
        onOpenChange={setArchiving}
        busy={busy}
        title={t("agents.archive.title", { name: agent.name })}
        body={`${t("agents.archive.body")}${running ? ` ${t("agents.archive.busy")}` : ""}`}
        confirm={t("agents.archive.confirm")}
        confirmVariant="secondary"
        onConfirm={() => void archive()}
      />
      <UnsavedDialog
        open={!!leaving}
        what={t(dirty.instructions ? "unsaved.what.instructions" : "unsaved.what.profile")}
        agent={agent.name}
        onCancel={() => setLeaving(undefined)}
        onDiscard={() => {
          guard.current?.discard();
          if (leaving) go(leaving);
        }}
        onSave={async () => {
          const ok = await guard.current?.save();
          if (ok && leaving) go(leaving);
          else setLeaving(undefined);
        }}
      />
      <div ref={statusRef} role="status" className="sr-only" />
    </div>
  );
}

/** Copies whose grants the user did not confirm: the notice shows on the copy once it opens (5.3). */
const grantsSkipped = new Set<string>();

/** Design 5.12: Salvar (primary), Descartar (ghost), Cancelar (initial focus). */
function UnsavedDialog({ open, what, agent, onSave, onDiscard, onCancel }: { open: boolean; what: string; agent: string; onSave: () => Promise<void>; onDiscard: () => void; onCancel: () => void }) {
  const t = useT();
  const [saving, setSaving] = useState(false);
  return (
    <A.Root open={open} onOpenChange={(o) => !o && onCancel()}>
      <A.Portal>
        <A.Overlay className="anim-overlay fixed inset-0 z-40 bg-overlay" />
        <A.Content className="anim-dialog fixed left-1/2 top-1/2 z-50 flex w-[calc(100vw-32px)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg bg-surface p-6 shadow-overlay">
          <A.Title className="text-lg font-semibold">{t("unsaved.title")}</A.Title>
          <A.Description className="text-muted">{t("unsaved.body", { what, agent })}</A.Description>
          <div className="flex flex-wrap justify-end gap-2">
            <A.Cancel asChild>
              <Button>{t("common.cancel")}</Button>
            </A.Cancel>
            <Button variant="ghost" onClick={onDiscard}>
              {t("common.discard")}
            </Button>
            <Button
              variant="primary"
              loading={saving}
              onClick={async () => {
                setSaving(true);
                try {
                  await onSave();
                } finally {
                  setSaving(false);
                }
              }}
            >
              {t("common.save")}
            </Button>
          </div>
        </A.Content>
      </A.Portal>
    </A.Root>
  );
}
