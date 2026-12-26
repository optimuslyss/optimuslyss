import { useRef, useState, type KeyboardEvent } from "react";
import * as Menu from "@radix-ui/react-dropdown-menu";
import { Ellipsis, LoaderCircle, Plus } from "lucide-react";
import type { ThreadSummary } from "../../api/bindings";
import { sortAgents, useCore } from "../../core/core";
import { useT, type MessageKey } from "../../i18n";
import { fmtDate, fmtTime, isToday, localDay } from "../../lib/format";
import { setPrefs, usePrefs } from "../../lib/prefs";
import { navigate } from "../../lib/router";
import { cn } from "../../lib/utils";
import { Button } from "../../components/ui/button";
import { ConfirmDialog } from "../../components/ui/dialog";
import { Banner, IconButton, menuItemClass, popoverClass, Skeleton } from "../../components/ui/misc";
import { inputClass } from "../../components/ui/field";
import { AgentAvatar } from "../../components/agent-avatar";
import { agentOf, defaultAgent } from "./ApprovalCard";
import { arrowNav } from "../../lib/keys";

type Group = "today" | "yesterday" | "week" | "month" | "older";

/** Local-date group of a thread (design §5.6.2). */
export function groupOf(iso: string, now = new Date()): Group {
  const day = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const diff = Math.round((day(now) - day(new Date(iso))) / 86_400_000);
  if (localDay(new Date(iso)) === localDay(now) || diff <= 0) return "today";
  if (diff === 1) return "yesterday";
  if (diff < 7) return "week";
  if (diff < 30) return "month";
  return "older";
}

export function ThreadList({ active }: { active?: string }) {
  const t = useT();
  const prefs = usePrefs();
  const { lang } = prefs;
  const core = useCore();
  const [filter, setFilter] = useState("");
  const [renaming, setRenaming] = useState<string>();
  const [deleting, setDeleting] = useState<ThreadSummary>();
  const [busy, setBusy] = useState(false);
  const listRef = useRef<HTMLDivElement>(null);
  const activeAgents = sortAgents((core.agents ?? []).filter((a) => !a.archived_at), lang);
  const filterOn = activeAgents.length >= 2 && !!filter;
  const threads = filterOn ? core.threads?.filter((th) => agentOf(core.agents, th.agent_id)?.id === filter) : core.threads;
  const assistant = defaultAgent(core.agents);
  // Roving focus: the list is one tab stop, the active (or first) thread.
  const tabbable = threads?.some((x) => x.id === active) ? active : threads?.[0]?.id;

  const groups = new Map<Group, ThreadSummary[]>();
  for (const th of threads ?? []) {
    const g = groupOf(th.updated_at);
    groups.set(g, [...(groups.get(g) ?? []), th]);
  }

  const focusItem = (id: string | undefined) =>
    setTimeout(() => (id ? listRef.current?.querySelector<HTMLElement>(`[data-id="${CSS.escape(id)}"]`) : document.getElementById("new-chat"))?.focus(), 0);

  async function rename(th: ThreadSummary, title: string) {
    setRenaming(undefined);
    const clean = title.trim();
    if (clean && clean !== th.title) {
      await core.api.threadRename({ thread_id: th.id, title: [...clean].slice(0, 100).join("") }).catch(() => {});
      await core.reloadThreads();
    }
    focusItem(th.id);
  }

  async function remove(th: ThreadSummary) {
    setBusy(true);
    const list = threads ?? [];
    const at = list.findIndex((x) => x.id === th.id);
    const next = list[at + 1] ?? list[at - 1];
    try {
      await core.api.threadDelete({ thread_id: th.id });
      await core.reloadThreads();
      setDeleting(undefined);
      if (th.id === active) navigate({ page: "chat", id: next?.id }, true);
      focusItem(next?.id);
    } finally {
      setBusy(false);
    }
  }

  function onItemKey(e: KeyboardEvent, th: ThreadSummary) {
    if (e.key === "F2") {
      e.preventDefault();
      setRenaming(th.id);
    } else if (e.key === "Delete") {
      e.preventDefault();
      setDeleting(th);
    }
  }

  return (
    <nav aria-label={t("chat.list.title")} data-region className="flex min-h-0 flex-1 flex-col">
      <div className="flex h-12 shrink-0 items-center justify-between border-b border-border px-4">
        <h2 className="font-semibold">{t("chat.list.title")}</h2>
        <IconButton id="new-chat" label={t("chat.list.new")} onClick={() => navigate({ page: "chat" })} data-close-list>
          <Plus aria-hidden />
        </IconButton>
      </div>
      {/* One-time M2 notice (C-1): M1 chats now belong to the migrated default agent. */}
      {!prefs.m2IntroSeen && assistant?.is_default && !!core.threads?.length && (
        <Banner
          tone="info"
          live={false}
          className="m-2 mb-0"
          onDismiss={() => setPrefs({ m2IntroSeen: true })}
          actions={
            <Button size="sm" onClick={() => navigate({ page: "agents", id: assistant.id, tab: "profile" })}>
              {t("chat.m2intro.open")}
            </Button>
          }
        >
          {t("chat.m2intro.body", { agent: assistant.name })}
        </Banner>
      )}
      {activeAgents.length >= 2 && (
        <div className="px-2 pt-2">
          <label htmlFor="thread-agent-filter" className="sr-only">
            {t("chat.list.filterLabel")}
          </label>
          <select id="thread-agent-filter" value={filter} onChange={(e) => setFilter(e.target.value)} className={cn(inputClass, "h-control-sm text-sm")}>
            <option value="">{t("chat.list.filterAgent")}</option>
            {activeAgents.map((a) => (
              <option key={a.id} value={a.id}>
                {a.name}
              </option>
            ))}
          </select>
        </div>
      )}
      <div
        ref={listRef}
        className="flex-1 overflow-y-auto p-2"
        onKeyDown={arrowNav}
        onScroll={(e) => {
          const el = e.currentTarget;
          if (core.threadsMore && el.scrollTop + el.clientHeight > el.scrollHeight - 120) void core.loadMoreThreads();
        }}
      >
        {!threads && !core.threadsError && (
          <div className="flex flex-col gap-3 p-2">
            {Array.from({ length: 6 }, (_, i) => (
              <Skeleton key={i} className="h-5" />
            ))}
          </div>
        )}
        {core.threadsError && (
          <div className="flex flex-col items-start gap-2 p-2">
            <p>{t("chat.list.loadError")}</p>
            <Button size="sm" onClick={() => void core.reloadThreads()}>
              {t("common.retry")}
            </Button>
          </div>
        )}
        {threads?.length === 0 && <p className="p-2 text-muted">{t("chat.list.empty")}</p>}
        {[...groups].map(([g, list]) => (
          <section key={g} className="mb-3">
            <h2 className="px-2 py-1 text-xs font-medium uppercase text-muted">{t(`chat.list.group.${g}` as MessageKey)}</h2>
            <ul>
              {list.map((th) => (
                <li key={th.id} className="group relative">
                  {renaming === th.id ? (
                    <input
                      aria-label={t("chat.list.renameLabel")}
                      defaultValue={th.title}
                      autoFocus
                      maxLength={100}
                      className="h-control w-full rounded-md border border-border-strong bg-surface px-2"
                      onKeyDown={(e) => {
                        if (e.key === "Enter") void rename(th, e.currentTarget.value);
                        if (e.key === "Escape") {
                          e.stopPropagation();
                          setRenaming(undefined);
                          focusItem(th.id);
                        }
                      }}
                      onBlur={(e) => void rename(th, e.currentTarget.value)}
                    />
                  ) : (
                    <>
                      <a
                        data-item
                        data-id={th.id}
                        href={`#/chat/${encodeURIComponent(th.id)}`}
                        aria-current={th.id === active ? "page" : undefined}
                        tabIndex={th.id === tabbable ? 0 : -1}
                        onKeyDown={(e) => onItemKey(e, th)}
                        className={cn(
                          "flex items-center gap-2.5 rounded-md py-1.5 pl-2 pr-9 hover:bg-background",
                          th.id === active && "bg-accent-soft hover:bg-accent-soft",
                        )}
                      >
                        {(() => {
                          const agent = agentOf(core.agents, th.agent_id);
                          return agent ? <AgentAvatar agent={agent} size={32} mood={th.pending_approvals ? "waiting" : th.busy ? "working" : "idle"} /> : null;
                        })()}
                        <span className="flex min-w-0 flex-1 flex-col">
                          <span className="truncate">{th.title}</span>
                          <span className="flex min-w-0 gap-1 text-xs text-muted">
                            {agentOf(core.agents, th.agent_id) && <span className="truncate">{agentOf(core.agents, th.agent_id)?.name}</span>}
                            {agentOf(core.agents, th.agent_id)?.archived_at && <span className="shrink-0">· {t("common.archived")}</span>}
                            <span className="tabular shrink-0">
                              · {isToday(th.updated_at) ? fmtTime(th.updated_at, lang) : fmtDate(th.updated_at, lang, { day: "2-digit", month: "2-digit" })}
                            </span>
                          </span>
                        </span>
                        {!!th.pending_approvals && (
                          <>
                            <span aria-hidden className="size-2 shrink-0 rounded-full bg-primary" />
                            <span className="sr-only">{t("chat.list.pending")}</span>
                          </>
                        )}
                        {th.busy && (
                          <>
                            <LoaderCircle aria-hidden className="spin size-3.5 text-muted" />
                            <span className="sr-only">{t("chat.list.generating")}</span>
                          </>
                        )}
                      </a>
                      <Menu.Root>
                        <Menu.Trigger asChild>
                          <button
                            type="button"
                            aria-label={`${t("common.more")}: ${th.title}`}
                            tabIndex={-1}
                            className="absolute right-1 top-1/2 flex size-7 -translate-y-1/2 items-center justify-center rounded-sm opacity-0 hover:bg-sunken focus:opacity-100 group-focus-within:opacity-100 group-hover:opacity-100 data-[state=open]:opacity-100"
                          >
                            <Ellipsis aria-hidden className="size-4" />
                          </button>
                        </Menu.Trigger>
                        <Menu.Portal>
                          <Menu.Content align="end" className={popoverClass}>
                            <Menu.Item className={menuItemClass} onSelect={() => setRenaming(th.id)}>
                              {t("chat.list.rename")}
                              <kbd className="ml-auto text-xs text-muted">F2</kbd>
                            </Menu.Item>
                            <Menu.Item className={cn(menuItemClass, "text-destructive")} onSelect={() => setDeleting(th)}>
                              {t("chat.list.delete")}
                              <kbd className="ml-auto text-xs text-muted">Delete</kbd>
                            </Menu.Item>
                          </Menu.Content>
                        </Menu.Portal>
                      </Menu.Root>
                    </>
                  )}
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
      <ConfirmDialog
        open={!!deleting}
        onOpenChange={(o) => !o && setDeleting(undefined)}
        busy={busy}
        title={t("chat.delete.title", { title: deleting?.title ?? "" })}
        body={t("chat.delete.body")}
        confirm={t("chat.delete.confirm")}
        onConfirm={() => deleting && void remove(deleting)}
      />
    </nav>
  );
}
