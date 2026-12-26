import { lazy, Suspense, useRef, useState, type ReactNode } from "react";
import { ChevronRight, FolderPlus, Plus, Settings2, Users } from "lucide-react";
import type { Project, ThreadSummary } from "../../api/bindings";
import { sortAgents, useCore } from "../../core/core";
import { useT } from "../../i18n";
import { arrowNav } from "../../lib/keys";
import { setPrefs, usePrefs } from "../../lib/prefs";
import { navigate } from "../../lib/router";
import { cn } from "../../lib/utils";
import { AgentAvatar } from "../../components/agent-avatar";
import { Button } from "../../components/ui/button";
import { Banner, IconButton, Skeleton } from "../../components/ui/misc";
import { Segmented } from "../../components/ui/segmented";
import { agentOf, defaultAgent } from "./ApprovalCard";
import { SessionRow, type RowActions } from "./SessionRow";
import { startChatWithAgent } from "./session";

const DeleteSessionDialog = lazy(() => import("../projects/DeleteSessionDialog").then((m) => ({ default: m.DeleteSessionDialog })));
const AddProjectDialog = lazy(() => import("../projects/AddProjectDialog").then((m) => ({ default: m.AddProjectDialog })));
const NewSessionDialog = lazy(() => import("../projects/NewSessionDialog").then((m) => ({ default: m.NewSessionDialog })));
const ProjectSettingsDialog = lazy(() => import("../projects/ProjectSettingsDialog").then((m) => ({ default: m.ProjectSettingsDialog })));

type Mode = "projects" | "bots";
/** What the dialog on top is about; one at a time. */
type Open = { kind: "add" } | { kind: "session" | "settings"; project: Project } | { kind: "delete"; thread: ThreadSummary };

/** Folded groups, for this session only: no project or bot id goes to disk. */
const folded = new Set<string>();

/**
 * The list of conversations (design M3 5.1), organised by project or by bot: two views of the
 * same sessions. A bot's session in a project is in both; one with no bot, only in Projects.
 */
export function ThreadList({ active }: { active?: string }) {
  const t = useT();
  const prefs = usePrefs();
  const core = useCore();
  const mode = prefs.listMode;
  const [renaming, setRenaming] = useState<string>();
  const [open, setOpen] = useState<Open>();
  const [, refold] = useState(0);
  const listRef = useRef<HTMLDivElement>(null);
  const threads = core.threads ?? [];
  const inMode = (m: Mode) => threads.filter((th) => (m === "projects" ? !!th.project_id : !th.direct));
  const waiting = (m: Mode) => inMode(m).filter((th) => th.pending_approvals).length;
  const assistant = defaultAgent(core.agents);

  const shown = inMode(mode);
  const visible = shown.filter((th) => !folded.has((mode === "projects" ? th.project_id : (th.agent_id ?? assistant?.id)) ?? ""));
  const tabbable = visible.some((x) => x.id === active) ? active : visible[0]?.id;
  const focusItem = (id: string | undefined) =>
    setTimeout(() => (id ? listRef.current?.querySelector<HTMLElement>(`[data-id="${CSS.escape(id)}"]`) : document.getElementById("new-chat"))?.focus(), 0);

  const rows: RowActions = {
    active,
    tabbable,
    renaming,
    onRename: (id) => {
      if (!id) focusItem(renaming);
      setRenaming(id);
    },
    onRenamed: (th, title) => {
      setRenaming(undefined);
      const clean = title.trim();
      void (async () => {
        if (clean && clean !== th.title) {
          await core.api.threadRename({ thread_id: th.id, title: [...clean].slice(0, 100).join("") }).catch(() => {});
          await core.reloadThreads();
        }
        focusItem(th.id);
      })();
    },
    onDelete: (thread) => setOpen({ kind: "delete", thread }),
  };

  const fold = (id: string) => {
    if (!folded.delete(id)) folded.add(id);
    refold((n) => n + 1);
  };

  return (
    <nav aria-label={t("chat.list.title")} data-region className="flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 items-center gap-1 px-2 pb-1 pt-2.5">
        <h2 className="sr-only">{t("chat.list.title")}</h2>
        <Segmented
          label={t("list.mode")}
          hideLabel
          fill
          name="list-mode"
          value={mode}
          onChange={(listMode) => setPrefs({ listMode })}
          options={(["projects", "bots"] as const).map((id) => {
            const n = waiting(id);
            return {
              id,
              label: t(`list.mode.${id}`),
              extra: id !== mode && n > 0 && (
                <>
                  <span aria-hidden className="tabular flex h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1 text-xs leading-none text-primary-foreground">
                    {n}
                  </span>
                  <span className="sr-only">, {t("list.mode.waiting", { count: n })}</span>
                </>
              ),
            };
          })}
        />
        {mode === "projects" ? (
          <IconButton id="new-chat" label={t("projects.add")} onClick={() => setOpen({ kind: "add" })}>
            <FolderPlus aria-hidden />
          </IconButton>
        ) : (
          <IconButton id="new-chat" label={t("chat.list.new")} onClick={() => navigate({ page: "chat" })} data-close-list>
            <Plus aria-hidden />
          </IconButton>
        )}
      </div>
      {/* One-time M2 notice (C-1): M1 chats now belong to the migrated default agent. */}
      {!prefs.m2IntroSeen && mode === "bots" && assistant?.is_default && !!core.threads?.length && (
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
      <div
        ref={listRef}
        className="flex-1 overflow-y-auto p-2"
        onKeyDown={arrowNav}
        onScroll={(e) => {
          const el = e.currentTarget;
          if (core.threadsMore && el.scrollTop + el.clientHeight > el.scrollHeight - 120) void core.loadMoreThreads();
        }}
      >
        {!core.threads && !core.threadsError && (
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
        {core.threads && (mode === "projects" ? <ByProject rows={rows} fold={fold} open={setOpen} /> : <ByBot rows={rows} fold={fold} />)}
      </div>
      <Suspense>
        {open?.kind === "delete" && (
          <DeleteSessionDialog
            thread={open.thread}
            onClose={() => setOpen(undefined)}
            onDeleted={() => {
              const at = visible.findIndex((x) => x.id === open.thread.id);
              const next = visible[at + 1] ?? visible[at - 1];
              setOpen(undefined);
              if (open.thread.id === active) navigate({ page: "chat", id: next?.id }, true);
              focusItem(next?.id);
            }}
          />
        )}
        {open?.kind === "add" && <AddProjectDialog onClose={() => setOpen(undefined)} onAdded={(project) => setOpen({ kind: "session", project })} />}
        {open?.kind === "session" && <NewSessionDialog key={open.project.id} project={open.project} onClose={() => setOpen(undefined)} onSettings={() => setOpen({ kind: "settings", project: open.project })} />}
        {open?.kind === "settings" && <ProjectSettingsDialog key={open.project.id} project={open.project} onClose={() => setOpen(undefined)} />}
      </Suspense>
    </nav>
  );
}

/** A foldable group: its button, its actions and, when open, its sessions. */
function Group({ id, name, face, note, actions, fold, children }: { id: string; name: string; face?: ReactNode; note?: string; actions?: ReactNode; fold: (id: string) => void; children: ReactNode }) {
  const shut = folded.has(id);
  return (
    <section className="mb-2">
      <div className="group/head flex items-center gap-0.5">
        <h3 className="min-w-0 flex-1">
          <button type="button" aria-expanded={!shut} onClick={() => fold(id)} className="flex w-full items-center gap-1.5 rounded-md px-1 py-1 text-left font-medium hover:bg-background">
            <ChevronRight aria-hidden className={cn("size-4 shrink-0 text-muted transition-transform", !shut && "rotate-90")} />
            {face}
            <span className="truncate">{name}</span>
            {note && <span className="truncate text-xs font-normal text-muted">{note}</span>}
          </button>
        </h3>
        {actions}
      </div>
      {!shut && children}
    </section>
  );
}

function Rows({ threads, rows, inProject, empty }: { threads: ThreadSummary[]; rows: RowActions; inProject?: boolean; empty?: string }) {
  if (!threads.length) return empty ? <p className="px-7 py-1 text-sm text-muted">{empty}</p> : null;
  return (
    <ul className="mt-0.5 pl-2">
      {threads.map((th) => (
        <SessionRow key={th.id} th={th} rows={rows} inProject={inProject} />
      ))}
    </ul>
  );
}

function ByProject({ rows, fold, open }: { rows: RowActions; fold: (id: string) => void; open: (o: Open) => void }) {
  const t = useT();
  const core = useCore();
  if (core.projectsError)
    return (
      <div className="flex flex-col items-start gap-2 p-2">
        <p>{t("projects.loadError")}</p>
        <Button size="sm" onClick={() => void core.reloadProjects()}>
          {t("common.retry")}
        </Button>
      </div>
    );
  const live = core.projects?.filter((p) => !p.archived_at) ?? [];
  const archived = core.projects?.filter((p) => p.archived_at) ?? [];
  return (
    <>
      {core.projects && !live.length && (
        <div className="flex flex-col items-start gap-2 p-2">
          <h3 className="font-medium">{t("projects.empty.title")}</h3>
          <p className="text-sm text-muted">{t("projects.empty.body")}</p>
          <Button size="sm" onClick={() => open({ kind: "add" })}>
            <FolderPlus aria-hidden />
            {t("projects.add")}
          </Button>
        </div>
      )}
      {live.map((p) => (
        <Group
          key={p.id}
          id={p.id}
          name={p.name}
          fold={fold}
          actions={
            <>
              <IconButton label={t("projects.settings", { name: p.name })} className="size-7 opacity-0 focus-visible:opacity-100 group-focus-within/head:opacity-100 group-hover/head:opacity-100" onClick={() => open({ kind: "settings", project: p })}>
                <Settings2 aria-hidden />
              </IconButton>
              <IconButton label={t("projects.newSession", { name: p.name })} className="size-7" onClick={() => open({ kind: "session", project: p })}>
                <Plus aria-hidden />
              </IconButton>
            </>
          }
        >
          <Rows threads={core.threads?.filter((th) => th.project_id === p.id) ?? []} rows={rows} inProject empty={t("projects.noSessions")} />
        </Group>
      ))}
      {archived.length > 0 && (
        <details className="px-1 text-sm text-muted">
          <summary className="cursor-pointer py-1">{t("projects.archived", { count: archived.length })}</summary>
          <ul>
            {archived.map((p) => (
              <li key={p.id}>
                <button
                  type="button"
                  aria-label={t("projects.restore", { name: p.name })}
                  onClick={() => void core.api.projectArchive({ project_id: p.id, archived: false }).then(core.reloadProjects, () => {})}
                  className="w-full truncate rounded-md px-5 py-1 text-left hover:bg-background"
                >
                  {p.name}
                </button>
              </li>
            ))}
          </ul>
        </details>
      )}
    </>
  );
}

function ByBot({ rows, fold }: { rows: RowActions; fold: (id: string) => void }) {
  const t = useT();
  const { lang } = usePrefs();
  const core = useCore();
  const threads = (core.threads ?? []).filter((th) => !th.direct);
  const teams = Object.values(core.teams).filter((team) => core.projects?.some((p) => p.id === team.project_id && !p.archived_at));
  // A group's sessions are its coordinator's, in its project.
  const teamOf = (th: ThreadSummary) => teams.find((x) => x.project_id === th.project_id && x.coordinator_id === th.agent_id);
  const bots = sortAgents((core.agents ?? []).filter((a) => !a.archived_at || threads.some((th) => th.agent_id === a.id)), lang);
  const label = "px-2 pb-0.5 pt-1 text-xs font-medium uppercase text-muted";
  return (
    <>
      {teams.length > 0 && (
        <>
          <p className={label}>{t("list.groups")}</p>
          {teams.map((team) => (
            <Group
              key={team.id}
              id={team.id}
              name={team.name}
              note={core.projects?.find((p) => p.id === team.project_id)?.name}
              fold={fold}
              face={<Users aria-hidden className="size-4 shrink-0 text-muted" />}
            >
              <Rows threads={threads.filter((th) => teamOf(th)?.id === team.id)} rows={rows} inProject />
            </Group>
          ))}
          <p className={label}>{t("list.bots")}</p>
        </>
      )}
      {bots.map((a) => (
        <Group
          key={a.id}
          id={a.id}
          name={a.name}
          fold={fold}
          face={<AgentAvatar agent={a} size={24} />}
          actions={
            !a.archived_at && (
              <IconButton
                label={t("list.newWith", { name: a.name })}
                data-close-list
                className="size-7 opacity-0 focus-visible:opacity-100 group-focus-within/head:opacity-100 group-hover/head:opacity-100"
                onClick={() => startChatWithAgent(a.id)}
              >
                <Plus aria-hidden />
              </IconButton>
            )
          }
        >
          <Rows threads={threads.filter((th) => agentOf(core.agents, th.agent_id)?.id === a.id && !teamOf(th))} rows={rows} />
        </Group>
      ))}
      {!threads.length && <p className="p-2 text-muted">{t("chat.list.empty")}</p>}
    </>
  );
}
