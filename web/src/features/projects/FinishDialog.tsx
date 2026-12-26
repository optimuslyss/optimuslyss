import { useEffect, useState } from "react";
import type { ApiError, Workspace, WorkspaceChanges } from "../../api/bindings";
import { asApiError, useCore } from "../../core/core";
import { errorText, useT } from "../../i18n";
import { Button } from "../../components/ui/button";
import { Dialog } from "../../components/ui/dialog";
import { Field, Input, textareaClass } from "../../components/ui/field";
import { Banner, Skeleton } from "../../components/ui/misc";

/** "Finalizar" (design M3 5.6): the worktree becomes a pull request, or its new commits go to it. */
export function FinishDialog({ workspace, title: suggested, onClose, onDone }: { workspace: Workspace; title: string; onClose: () => void; onDone: (w: Workspace) => void }) {
  const t = useT();
  const { api } = useCore();
  const [changes, setChanges] = useState<WorkspaceChanges>();
  const [title, setTitle] = useState(suggested);
  const [body, setBody] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ApiError>();
  const branch = workspace.branch ?? "";
  const again = workspace.pr_number !== null;

  // Read now: the panel may be closed, or a commit may have just landed.
  useEffect(() => {
    api.workspaceChanges({ workspace_id: workspace.id }).then(setChanges, (e) => setError(asApiError(e)));
  }, [api, workspace.id]);
  const description =
    body ??
    [...(changes?.commits ?? [])]
      .reverse()
      .map((c) => `- ${c.subject}`)
      .join("\n");
  const none = changes?.commits.length === 0;

  async function send() {
    setBusy(true);
    setError(undefined);
    try {
      onDone(await api.workspaceFinish({ workspace_id: workspace.id, title: title.trim(), body: description }));
    } catch (e) {
      setError(asApiError(e));
      setBusy(false);
    }
  }

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={t(again ? "finish.again" : "finish.title")} description={again ? t("finish.bodyAgain", { branch, number: workspace.pr_number ?? "" }) : t("finish.body", { branch })} busy={busy}>
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          void send();
        }}
      >
        {error && error.code !== "confirmation_cancelled" && <Banner tone="danger">{errorText(t, error)}</Banner>}
        {!changes && !error && <Skeleton className="h-10" />}
        {none && (
          <Banner tone="info" live={false}>
            {t("finish.nothing")}
          </Banner>
        )}
        {changes && !none && changes.uncommitted > 0 && (
          <Banner tone="warning" live={false}>
            {t("finish.uncommitted", { count: changes.uncommitted })}
          </Banner>
        )}
        {changes && !none && !again && (
          <>
            <Field label={t("finish.name")}>{(p) => <Input {...p} value={title} maxLength={200} onChange={(e) => setTitle(e.target.value)} />}</Field>
            <Field label={t("finish.description")}>{(p) => <textarea {...p} rows={7} value={description} maxLength={20_000} onChange={(e) => setBody(e.target.value)} className={textareaClass} />}</Field>
          </>
        )}
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="primary" loading={busy} disabled={!changes || none || !title.trim()}>
            {t(again ? "finish.sendAgain" : "finish.send")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
