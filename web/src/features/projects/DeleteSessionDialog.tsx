import { useState } from "react";
import type { ApiError, ThreadSummary } from "../../api/bindings";
import { asApiError, useCore } from "../../core/core";
import { errorText, useT } from "../../i18n";
import { ConfirmDialog } from "../../components/ui/dialog";

/**
 * Deleting a conversation (design M1 5.6.2, M3 5.5). In a worktree, its folder is a choice of its
 * own, off by default; with work only the folder has, the dialog says how much before it goes.
 */
export function DeleteSessionDialog({ thread, onClose, onDeleted }: { thread: ThreadSummary; onClose: () => void; onDeleted: () => void }) {
  const t = useT();
  const core = useCore();
  const [folder, setFolder] = useState(false);
  const [work, setWork] = useState<ApiError>();
  const [error, setError] = useState<ApiError>();
  const [busy, setBusy] = useState(false);
  // The folder may serve other sessions: then it is not this one's to remove.
  const alone = !core.threads?.some((x) => x.id !== thread.id && x.workspace_id === thread.workspace_id);
  const offer = thread.branch && alone ? thread.workspace_id : undefined;

  async function run() {
    setBusy(true);
    setError(undefined);
    try {
      if (offer && folder) await core.api.workspaceRemove({ workspace_id: offer, discard: !!work });
      await core.api.threadDelete({ thread_id: thread.id });
      await core.reloadThreads();
      onDeleted();
    } catch (e) {
      const err = asApiError(e);
      if (err.code === "workspace_has_work") setWork(err);
      else setError(err);
      setBusy(false);
    }
  }

  return (
    <ConfirmDialog
      open
      onOpenChange={(o) => !o && onClose()}
      busy={busy}
      title={t(thread.project_id ? "session.delete.title" : "chat.delete.title", { title: thread.title || thread.branch || t("list.untitled") })}
      confirm={t(work ? "session.delete.discard" : "chat.delete.confirm")}
      onConfirm={() => void run()}
      body={
        <span className="flex flex-col gap-3">
          <span>{t(thread.project_id ? "session.delete.body" : "chat.delete.body")}</span>
          {offer && (
            <label className="flex items-start gap-2 text-foreground">
              <input
                type="checkbox"
                checked={folder}
                disabled={busy}
                onChange={(e) => {
                  setFolder(e.target.checked);
                  setWork(undefined);
                }}
                className="mt-0.5 size-4 accent-primary"
              />
              <span className="flex flex-col">
                {t("session.delete.worktree", { branch: thread.branch ?? "" })}
                <span className="text-xs text-muted">{t("session.delete.keeps")}</span>
              </span>
            </label>
          )}
          {work && (
            <span role="alert" className="rounded-md bg-danger-soft px-3 py-2 text-foreground">
              {t("session.delete.work", { files: work.params.files ?? "0", commits: work.params.commits ?? "0" })}
            </span>
          )}
          {error && (
            <span role="alert" className="text-destructive">
              {errorText(t, error)}
            </span>
          )}
        </span>
      }
    />
  );
}
