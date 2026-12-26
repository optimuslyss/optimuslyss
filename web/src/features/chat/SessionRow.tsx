import * as Menu from "@radix-ui/react-dropdown-menu";
import { Bot, CircleAlert, CircleCheck, Ellipsis, GitBranch, LoaderCircle } from "lucide-react";
import type { ThreadSummary } from "../../api/bindings";
import { useCore } from "../../core/core";
import { useT } from "../../i18n";
import { fmtDate, fmtTime, isToday } from "../../lib/format";
import { usePrefs } from "../../lib/prefs";
import { cn } from "../../lib/utils";
import { menuItemClass, popoverClass } from "../../components/ui/misc";
import { AgentAvatar } from "../../components/agent-avatar";
import { agentOf } from "./ApprovalCard";
import { useModelName } from "./MessageView";

export type RowActions = {
  active?: string;
  /** The row that is the list's one tab stop. */
  tabbable?: string;
  renaming?: string;
  onRename: (id: string | undefined) => void;
  onRenamed: (th: ThreadSummary, title: string) => void;
  onDelete: (th: ThreadSummary) => void;
};

/**
 * A conversation in the list, in both modes (design M3 5.1): who answers, title, where, when and
 * its state in icon and words. `inProject`: the project is the group above, so it is not repeated.
 */
export function SessionRow({ th, inProject, rows }: { th: ThreadSummary; inProject?: boolean; rows: RowActions }) {
  const t = useT();
  const { lang } = usePrefs();
  const core = useCore();
  const modelName = useModelName();
  const agent = th.direct ? undefined : agentOf(core.agents, th.agent_id);
  const project = th.project_id ? core.projects?.find((p) => p.id === th.project_id) : undefined;
  const title = th.title || th.branch || t("list.untitled");
  // Under a bot, its name would only repeat the group's: the model says more.
  const who = th.direct ? modelName(th.last_model) || t("list.model") : inProject ? agent?.name : modelName(th.last_model);
  const where = th.project_id && (th.branch ?? (inProject ? t("session.where.root") : undefined));
  const ended = core.unseen[th.id];
  const time = isToday(th.updated_at) ? fmtTime(th.updated_at, lang) : fmtDate(th.updated_at, lang, { day: "2-digit", month: "2-digit" });

  if (rows.renaming === th.id)
    return (
      <li>
        <input
          aria-label={t("chat.list.renameLabel")}
          defaultValue={th.title}
          autoFocus
          maxLength={100}
          className="h-control w-full rounded-md border border-border-strong bg-surface px-2"
          onKeyDown={(e) => {
            if (e.key === "Enter") rows.onRenamed(th, e.currentTarget.value);
            if (e.key === "Escape") {
              e.stopPropagation();
              rows.onRename(undefined);
            }
          }}
          onBlur={(e) => rows.onRenamed(th, e.currentTarget.value)}
        />
      </li>
    );
  return (
    <li className="group relative">
      <a
        data-item
        data-id={th.id}
        href={`#/chat/${encodeURIComponent(th.id)}`}
        aria-current={th.id === rows.active ? "page" : undefined}
        tabIndex={th.id === rows.tabbable ? 0 : -1}
        onKeyDown={(e) => {
          if (e.key !== "F2" && e.key !== "Delete") return;
          e.preventDefault();
          if (e.key === "F2") rows.onRename(th.id);
          else rows.onDelete(th);
        }}
        className={cn("flex items-center gap-2.5 rounded-md px-2 py-1.5 hover:bg-background", th.id === rows.active && "bg-accent-soft hover:bg-accent-soft")}
      >
        {th.direct ? (
          <span aria-hidden className="flex size-8 shrink-0 items-center justify-center rounded-md border border-border bg-surface text-muted">
            <Bot className="size-4" />
          </span>
        ) : (
          agent && <AgentAvatar agent={agent} size={32} mood={th.pending_approvals ? "waiting" : th.busy ? "working" : "idle"} />
        )}
        <span className="flex min-w-0 flex-1 flex-col">
          <span className={cn("truncate", ended && "font-semibold")}>{title}</span>
          <span className="flex min-w-0 items-center gap-1 text-xs text-muted">
            {!inProject && project && (
              <>
                <span className="max-w-24 shrink-0 truncate">{project.name}</span>
                <span aria-hidden>·</span>
              </>
            )}
            {where && (
              <>
                {th.branch && <GitBranch aria-hidden className="size-3 shrink-0" />}
                <span className="truncate">{where}</span>
              </>
            )}
            {where && inProject && who && <span className="sr-only">, </span>}
            {/* Beside a branch, the picture says who; the name is for screen readers. */}
            {who && (inProject || !where) && <span className={where ? "sr-only" : "truncate"}>{who}</span>}
            {agent?.archived_at && <span className="shrink-0">· {t("common.archived")}</span>}
          </span>
        </span>
        <span className="tabular shrink-0 self-start pt-0.5 text-xs text-muted transition-opacity group-focus-within:opacity-0 group-hover:opacity-0">{time}</span>
        {th.pending_approvals ? (
          <>
            <CircleAlert aria-hidden className="size-4 shrink-0 text-warning" />
            <span className="sr-only">{t("chat.list.pending")}</span>
          </>
        ) : th.busy ? (
          <>
            <LoaderCircle aria-hidden className="spin size-3.5 shrink-0 text-muted" />
            <span className="sr-only">{t("chat.list.generating")}</span>
          </>
        ) : (
          ended && (
            <>
              {ended === "done" ? <CircleCheck aria-hidden className="size-4 shrink-0 text-success" /> : <CircleAlert aria-hidden className="size-4 shrink-0 text-destructive" />}
              <span className="sr-only">{t(ended === "done" ? "list.done" : "list.failed")}</span>
            </>
          )
        )}
      </a>
      <Menu.Root>
        <Menu.Trigger asChild>
          <button
            type="button"
            aria-label={`${t("common.more")}: ${title}`}
            tabIndex={-1}
            className="absolute right-1 top-1/2 flex size-7 -translate-y-1/2 items-center justify-center rounded-sm opacity-0 hover:bg-sunken focus:opacity-100 group-focus-within:opacity-100 group-hover:opacity-100 data-[state=open]:opacity-100"
          >
            <Ellipsis aria-hidden className="size-4" />
          </button>
        </Menu.Trigger>
        <Menu.Portal>
          <Menu.Content align="end" className={popoverClass}>
            <Menu.Item className={menuItemClass} onSelect={() => rows.onRename(th.id)}>
              {t("chat.list.rename")}
              <kbd className="ml-auto text-xs text-muted">F2</kbd>
            </Menu.Item>
            <Menu.Item className={cn(menuItemClass, "text-destructive")} onSelect={() => rows.onDelete(th)}>
              {t("chat.list.delete")}
              <kbd className="ml-auto text-xs text-muted">Delete</kbd>
            </Menu.Item>
          </Menu.Content>
        </Menu.Portal>
      </Menu.Root>
    </li>
  );
}
