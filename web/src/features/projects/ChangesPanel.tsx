import { useCallback, useEffect, useRef, useState } from "react";
import { ArrowLeft, ChevronRight, Copy, GitCommitHorizontal, RefreshCw, X } from "lucide-react";
import type { ApiError, FileChange, FileStatus, Workspace, WorkspaceChanges } from "../../api/bindings";
import { asApiError, isActive, useCore, useCoreEvent } from "../../core/core";
import { errorText, useT } from "../../i18n";
import { DrawerToggle } from "../../app/layout";
import { cn } from "../../lib/utils";
import { Banner, IconButton, Skeleton, useAnnouncer } from "../../components/ui/misc";
import { parseDiff, visible } from "./diff";

const LETTER: Record<FileStatus, string> = { added: "A", modified: "M", deleted: "D", renamed: "R" };
const TONE: Record<FileStatus, string> = { added: "text-success", modified: "text-warning", deleted: "text-destructive", renamed: "text-primary" };
/** Tools that may change files: the panel looks again shortly after one ends. */
const WRITES = /^(fs_(write|edit|delete)|shell_run)$|^(Bash|Write|Edit|MultiEdit)$|fileChange/;

/**
 * What a session changed (design M3 5.4): files with their diff under each one, and its commits.
 * Reads again when a turn ends, after a tool that writes, and on demand; no file watcher.
 */
export function ChangesPanel({ workspace, wide, onClose }: { workspace: Workspace; wide: boolean; onClose: () => void }) {
  const t = useT();
  const core = useCore();
  const { api } = core;
  const [data, setData] = useState<WorkspaceChanges>();
  const [error, setError] = useState<ApiError>();
  const [open, setOpen] = useState<string>();
  /** Goes up on every read, so an open diff reads again too. */
  const [version, setVersion] = useState(0);
  const [statusRef, announce] = useAnnouncer();

  const load = useCallback(async () => {
    try {
      const c = await api.workspaceChanges({ workspace_id: workspace.id });
      setData(c);
      setError(undefined);
      setVersion((v) => v + 1);
    } catch (e) {
      setError(asApiError(e));
    }
  }, [api, workspace.id]);

  useEffect(() => {
    const timer = setTimeout(() => void load(), 0);
    return () => clearTimeout(timer);
  }, [load]);

  const soon = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(soon.current), []);
  useCoreEvent((e) => {
    const d = e.data;
    const mine = (id: string) => core.threads?.find((th) => th.id === id)?.workspace_id === workspace.id;
    if (d.kind === "task_updated" && !isActive(d.status) && mine(d.thread_id)) void load();
    else if (d.kind === "task_stream" && d.deltas.some((x) => x.tool?.status === "done" && WRITES.test(x.tool.name))) {
      clearTimeout(soon.current);
      soon.current = setTimeout(() => void load(), 700);
    }
  });

  const added = data?.files.reduce((n, f) => n + (f.added ?? 0), 0) ?? 0;
  const removed = data?.files.reduce((n, f) => n + (f.removed ?? 0), 0) ?? 0;
  const branch = workspace.branch ?? "";

  return (
    <aside aria-label={t("changes.title")} data-region className={cn("flex min-h-0 flex-col bg-background", wide ? "w-[440px] shrink-0 border-l border-border" : "min-w-0 flex-1")}>
      <header className="flex h-12 shrink-0 items-center gap-2 border-b border-border px-3">
        {!wide && (
          <>
            <DrawerToggle />
            <IconButton label={t("changes.back")} onClick={onClose}>
              <ArrowLeft aria-hidden />
            </IconButton>
          </>
        )}
        <h2 className="font-semibold">{t("changes.title")}</h2>
        {data && data.total > 0 && (
          <span className="tabular text-sm">
            <span className="sr-only">
              {t("changes.files", { count: data.total })}, {t("changes.lines", { added, removed })}
            </span>
            <span aria-hidden>
              <span className="text-muted">{data.total}</span> <span className="text-success">+{added}</span> <span className="text-destructive">−{removed}</span>
            </span>
          </span>
        )}
        <span className="flex-1" />
        <IconButton
          label={t("changes.path")}
          onClick={() => void navigator.clipboard.writeText(workspace.path).then(() => announce(t("changes.copied")), () => {})}
        >
          <Copy aria-hidden />
        </IconButton>
        <IconButton label={t("changes.refresh")} onClick={() => void load()}>
          <RefreshCw aria-hidden />
        </IconButton>
        {wide && (
          <IconButton label={t("changes.hide")} onClick={onClose}>
            <X aria-hidden />
          </IconButton>
        )}
      </header>
      <div ref={statusRef} role="status" className="sr-only" />
      <div className="min-h-0 flex-1 overflow-y-auto">
        {error ? (
          <div className="p-3">
            {error.code === "not_a_repository" || error.code === "git_not_found" ? <p className="text-muted">{t(error.code === "git_not_found" ? "errors.git_not_found" : "changes.notRepo")}</p> : <Banner tone="danger">{errorText(t, error)}</Banner>}
          </div>
        ) : !data ? (
          <div className="flex flex-col gap-3 p-3">
            <Skeleton className="h-5" />
            <Skeleton className="h-5 w-2/3" />
          </div>
        ) : (
          <>
            <div className="flex flex-col gap-2 border-b border-border px-3 py-2 text-sm text-muted">
              <p>
                {workspace.worktree ? t("changes.since", { base: workspace.base ?? "" }) : t("changes.sinceCommit")}
                {data.commits.length > 0 && data.uncommitted > 0 && ` · ${t("changes.uncommitted", { count: data.uncommitted })}`}
              </p>
              {data.published === "moved" && (
                <Banner tone="warning" live={false}>
                  {t("changes.moved", { branch })}
                </Banner>
              )}
              {data.published === "checked_out" && (
                <Banner tone="info" live={false}>
                  {t("changes.checkedOut", { branch })}
                </Banner>
              )}
              {data.commits.length > 0 && (
                <details>
                  <summary className="cursor-pointer">
                    {t("changes.commits", { count: data.commits.length })}
                    {data.published === "published" && <span className="sr-only">. {t("changes.published")}</span>}
                  </summary>
                  <ul className="mt-1 flex flex-col gap-1">
                    {data.commits.map((c) => (
                      <li key={c.sha} className="flex items-center gap-1.5">
                        <GitCommitHorizontal aria-hidden className="size-4 shrink-0" />
                        <span className="min-w-0 flex-1 truncate text-foreground">{visible(c.subject)}</span>
                        <code className="font-mono text-xs">{c.sha.slice(0, 7)}</code>
                      </li>
                    ))}
                  </ul>
                </details>
              )}
            </div>
            {data.total === 0 && <p className="p-3 text-muted">{t("changes.empty")}</p>}
            <ul>
              {data.files.map((f) => (
                <li key={f.path} className="border-b border-border">
                  <FileRow file={f} open={open === f.path} onToggle={() => setOpen(open === f.path ? undefined : f.path)} />
                  {open === f.path && <Diff key={version} workspaceId={workspace.id} file={f} />}
                </li>
              ))}
            </ul>
            {data.total > data.files.length && <p className="p-3 text-sm text-muted">{t("changes.more", { shown: data.files.length, total: data.total })}</p>}
          </>
        )}
      </div>
    </aside>
  );
}

function FileRow({ file, open, onToggle }: { file: FileChange; open: boolean; onToggle: () => void }) {
  const t = useT();
  const at = file.path.lastIndexOf("/");
  return (
    <button type="button" aria-expanded={open} onClick={onToggle} className="flex w-full items-center gap-2 px-3 py-1.5 text-left hover:bg-sunken">
      <ChevronRight aria-hidden className={cn("size-4 shrink-0 text-muted transition-transform", open && "rotate-90")} />
      <span aria-hidden className={cn("w-3 shrink-0 text-center font-mono text-sm font-semibold", TONE[file.status])}>
        {LETTER[file.status]}
      </span>
      <span className="sr-only">{t(`changes.status.${file.status}`)}:</span>
      <span className="flex min-w-0 flex-1 items-baseline gap-1.5">
        <span className="shrink-0 truncate">{visible(file.path.slice(at + 1))}</span>
        {at > 0 && <span className="min-w-0 truncate text-xs text-muted">{visible(file.path.slice(0, at))}</span>}
      </span>
      {file.added !== null && file.removed !== null && (
        <span aria-hidden className="tabular shrink-0 text-xs">
          <span className="text-success">+{file.added}</span> <span className="text-destructive">−{file.removed}</span>
        </span>
      )}
    </button>
  );
}

function Diff({ workspaceId, file }: { workspaceId: string; file: FileChange }) {
  const t = useT();
  const { api } = useCore();
  const [text, setText] = useState<string | null>();
  const [error, setError] = useState<ApiError>();
  const binary = file.added === null;
  useEffect(() => {
    if (binary) return;
    let live = true;
    api.workspaceDiff({ workspace_id: workspaceId, path: file.path }).then(
      (d) => live && setText(d.text),
      (e) => live && setError(asApiError(e)),
    );
    return () => {
      live = false;
    };
  }, [api, workspaceId, file.path, binary]);

  const say = (s: string) => <p className="px-3 pb-2 pl-9 text-sm text-muted">{s}</p>;
  const from = file.old_path && say(t("changes.renamedFrom", { path: visible(file.old_path) }));
  if (binary) return say(t("changes.binary"));
  if (error) return say(errorText(t, error));
  if (text === undefined) return <Skeleton className="mx-3 mb-2 h-10" />;
  if (text === null) return say(t("changes.tooLong"));
  const lines = parseDiff(text);
  return (
    <>
      {from}
      {!lines.length ? (
        say(t("changes.noLines"))
      ) : (
        <div role="group" aria-label={visible(file.path)} tabIndex={0} className="overflow-x-auto bg-sunken pb-1 font-mono text-xs leading-5">
          <table className="min-w-full border-collapse">
            <tbody>
              {lines.map((l, i) =>
                l.kind === "hunk" ? (
                  <tr key={i} className="text-muted">
                    <td colSpan={2} className="select-none px-2 text-right" aria-hidden>
                      ⋯
                    </td>
                    <td className="whitespace-pre px-1">{visible(l.text)}</td>
                  </tr>
                ) : (
                  <tr key={i} className={cn(l.kind === "add" && "bg-success-soft", l.kind === "del" && "bg-danger-soft")}>
                    <td className="tabular w-10 select-none pl-2 text-right text-muted">{l.line}</td>
                    {/* The sign, not only the colour (WCAG 1.4.1). */}
                    <td className={cn("w-4 select-none text-center", l.kind === "add" && "text-success", l.kind === "del" && "text-destructive")}>{l.kind === "add" ? "+" : l.kind === "del" ? "−" : ""}</td>
                    <td className="whitespace-pre pr-3">{visible(l.text)}</td>
                  </tr>
                ),
              )}
            </tbody>
          </table>
        </div>
      )}
    </>
  );
}
