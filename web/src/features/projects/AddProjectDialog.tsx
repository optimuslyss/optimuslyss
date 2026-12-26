import { useState } from "react";
import { FolderOpen } from "lucide-react";
import type { ApiError, Project } from "../../api/bindings";
import { asApiError, useCore } from "../../core/core";
import { errorText, useT } from "../../i18n";
import { Button } from "../../components/ui/button";
import { Dialog } from "../../components/ui/dialog";
import { Field, Input } from "../../components/ui/field";
import { Banner } from "../../components/ui/misc";

/** "Adicionar projeto" (design M3 5.2): the system's folder picker and a name. */
export function AddProjectDialog({ onClose, onAdded }: { onClose: () => void; onAdded: (p: Project) => void }) {
  const t = useT();
  const core = useCore();
  const [folder, setFolder] = useState<string>();
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ApiError>();

  async function choose() {
    setError(undefined);
    try {
      const { path } = await core.api.appPickFolder({});
      if (!path) return;
      setFolder(path);
      if (!name.trim()) setName(path.split(/[\\/]/).filter(Boolean).pop() ?? "");
    } catch (e) {
      setError(asApiError(e));
    }
  }

  async function save() {
    if (!folder || !name.trim()) return;
    setBusy(true);
    setError(undefined);
    try {
      const project = await core.api.projectCreate({ name: name.trim(), description: null, root_path: folder });
      await core.reloadProjects();
      onAdded(project);
    } catch (e) {
      setError(asApiError(e));
      setBusy(false);
    }
  }

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={t("projects.add")} busy={busy}>
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
      >
        {error && <Banner tone="danger">{errorText(t, error)}</Banner>}
        <div className="flex flex-col gap-1">
          <span className="text-sm font-medium">{t("projects.add.folder")}</span>
          <div className="flex items-center gap-2">
            <Button onClick={() => void choose()}>
              <FolderOpen aria-hidden />
              {t("projects.add.choose")}
            </Button>
            <code className="min-w-0 flex-1 truncate font-mono text-sm text-muted">{folder ?? t("projects.add.none")}</code>
          </div>
          <p className="text-xs text-muted">{t("projects.add.hint")}</p>
        </div>
        <Field label={t("projects.add.name")}>{(p) => <Input {...p} value={name} maxLength={80} onChange={(e) => setName(e.target.value)} />}</Field>
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="primary" loading={busy} disabled={!folder || !name.trim()}>
            {t("projects.add.save")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
