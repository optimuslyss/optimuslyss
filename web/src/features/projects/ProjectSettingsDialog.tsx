import { useCallback, useEffect, useState } from "react";
import { GitBranch, Trash2 } from "lucide-react";
import type { ApiError, Project, ProjectAccess, Workspace } from "../../api/bindings";
import { asApiError, sortAgents, useCore } from "../../core/core";
import { errorText, useT } from "../../i18n";
import { usePrefs } from "../../lib/prefs";
import { AgentAvatar } from "../../components/agent-avatar";
import { Button } from "../../components/ui/button";
import { ConfirmDialog, Dialog } from "../../components/ui/dialog";
import { Field, Input, inputClass } from "../../components/ui/field";
import { Banner, IconButton, Skeleton } from "../../components/ui/misc";

const check = "mt-0.5 size-4 accent-primary";

/** Project settings (design M3 5.3): name, trust, commands, bots, group and worktrees. */
export function ProjectSettingsDialog({ project, onClose }: { project: Project; onClose: () => void }) {
  const t = useT();
  const { lang } = usePrefs();
  const core = useCore();
  const { api } = core;
  const team = core.teams[project.id];
  const [name, setName] = useState(project.name);
  const [access, setAccess] = useState<ProjectAccess>();
  const [bots, setBots] = useState(project.agent_ids);
  const [teamName, setTeamName] = useState(team?.name ?? "");
  const [leader, setLeader] = useState(team?.coordinator_id ?? "");
  const [members, setMembers] = useState(team?.members.map((m) => m.agent_id) ?? []);
  const [folders, setFolders] = useState<Workspace[]>();
  const [removing, setRemoving] = useState<{ folder: Workspace; work?: ApiError }>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ApiError>();

  const loadFolders = useCallback(() => api.workspaceList({ project_id: project.id }).then((r) => setFolders(r.workspaces.filter((w) => w.worktree))), [api, project.id]);
  useEffect(() => {
    Promise.all([api.projectAccessGet({ project_id: project.id }).then(setAccess), loadFolders()]).catch((e) => setError(asApiError(e)));
  }, [api, project.id, loadFolders]);

  const agents = sortAgents((core.agents ?? []).filter((a) => !a.archived_at || bots.includes(a.id)), lang);
  const allowed = agents.filter((a) => bots.includes(a.id));
  const crew = members.filter((id) => bots.includes(id) && id !== leader);
  const teamOk = !leader || !bots.includes(leader) || crew.length > 0;

  async function save() {
    if (!access) return;
    setBusy(true);
    setError(undefined);
    try {
      if (name.trim() !== project.name) await api.projectUpdate({ project_id: project.id, name: name.trim(), description: project.description });
      await api.projectAccessSet({ project_id: project.id, trusted: access.trusted, direct_exec: access.direct_exec });
      await api.projectAgentsSet({ project_id: project.id, agent_ids: bots });
      if (leader && bots.includes(leader))
        await api.teamSet({
          project_id: project.id,
          name: teamName.trim() || t("projset.team"),
          coordinator_id: leader,
          members: crew.map((id) => ({ agent_id: id, role: team?.members.find((m) => m.agent_id === id)?.role ?? null })),
        });
      await core.reloadProjects();
      onClose();
    } catch (e) {
      setError(asApiError(e));
      setBusy(false);
    }
  }

  async function remove() {
    if (!removing) return;
    setBusy(true);
    try {
      await api.workspaceRemove({ workspace_id: removing.folder.id, discard: !!removing.work });
      setRemoving(undefined);
      await loadFolders();
    } catch (e) {
      const err = asApiError(e);
      if (err.code === "workspace_has_work") setRemoving({ ...removing, work: err });
      else {
        setRemoving(undefined);
        setError(err);
      }
    } finally {
      setBusy(false);
    }
  }

  const toggle = (list: string[], id: string) => (list.includes(id) ? list.filter((x) => x !== id) : [...list, id]);
  const legend = "mb-1 text-sm font-medium";

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={t("projset.title")} busy={busy && !removing}>
      <form
        className="flex flex-col gap-5"
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
      >
        {error && error.code !== "confirmation_cancelled" && <Banner tone="danger">{errorText(t, error)}</Banner>}
        <Field label={t("projects.add.name")} hint={project.root_path}>
          {(p) => <Input {...p} value={name} maxLength={80} onChange={(e) => setName(e.target.value)} />}
        </Field>
        {!access ? (
          !error && <Skeleton className="h-16" />
        ) : (
          <div className="flex flex-col gap-3">
            <label className="flex items-start gap-2">
              <input type="checkbox" checked={access.trusted} onChange={(e) => setAccess({ ...access, trusted: e.target.checked })} className={check} />
              <span className="flex flex-col">
                {t("projset.trusted")}
                <span className="text-xs text-muted">{t("projset.trusted.hint")}</span>
              </span>
            </label>
            <label className="flex items-start gap-2">
              <input type="checkbox" checked={access.direct_exec} disabled={!access.direct_ready} onChange={(e) => setAccess({ ...access, direct_exec: e.target.checked })} className={check} />
              <span className="flex flex-col">
                {t("projset.commands")}
                {!access.direct_ready && <span className="text-xs text-muted">{t("projset.commands.none")}</span>}
              </span>
            </label>
          </div>
        )}
        <fieldset>
          <legend className={legend}>{t("projset.bots")}</legend>
          <p className="mb-2 text-xs text-muted">{t("projset.bots.hint")}</p>
          <div className="grid grid-cols-2 gap-x-4 gap-y-1.5">
            {agents.map((a) => (
              <label key={a.id} className="flex min-w-0 items-center gap-2">
                <input type="checkbox" checked={bots.includes(a.id)} onChange={() => setBots((b) => toggle(b, a.id))} className="size-4 accent-primary" />
                <AgentAvatar agent={a} size={24} />
                <span className="truncate">{a.name}</span>
              </label>
            ))}
          </div>
        </fieldset>
        <fieldset>
          <legend className={legend}>{t("projset.team")}</legend>
          <p className="mb-2 text-xs text-muted">{t(allowed.length < 2 ? "projset.team.needBots" : "projset.team.hint")}</p>
          {allowed.length >= 2 && (
            <div className="flex flex-col gap-3">
              <div className="grid grid-cols-2 gap-3">
                <Field label={t("projset.team.coordinator")}>
                  {(p) => (
                    <select {...p} value={bots.includes(leader) ? leader : ""} onChange={(e) => setLeader(e.target.value)} className={inputClass}>
                      {!team && <option value="">{t("projset.team.nobody")}</option>}
                      {allowed.map((a) => (
                        <option key={a.id} value={a.id}>
                          {a.name}
                        </option>
                      ))}
                    </select>
                  )}
                </Field>
                {leader && <Field label={t("projset.team.name")}>{(p) => <Input {...p} value={teamName} maxLength={60} placeholder={t("projset.team")} onChange={(e) => setTeamName(e.target.value)} />}</Field>}
              </div>
              {leader && (
                <div role="group" aria-label={t("projset.team.members")} className="flex flex-wrap gap-x-4 gap-y-1.5">
                  <span aria-hidden className="w-full text-sm font-medium">
                    {t("projset.team.members")}
                  </span>
                  {allowed
                    .filter((a) => a.id !== leader)
                    .map((a) => (
                      <label key={a.id} className="flex items-center gap-2">
                        <input type="checkbox" checked={members.includes(a.id)} onChange={() => setMembers((m) => toggle(m, a.id))} className="size-4 accent-primary" />
                        {a.name}
                      </label>
                    ))}
                </div>
              )}
            </div>
          )}
        </fieldset>
        <section>
          <h3 className={legend}>{t("projset.worktrees")}</h3>
          {folders?.length === 0 && <p className="text-sm text-muted">{t("projset.worktrees.none")}</p>}
          <ul>
            {folders?.map((w) => (
              <li key={w.id} className="flex items-center gap-2">
                <GitBranch aria-hidden className="size-4 shrink-0 text-muted" />
                <span className="min-w-0 flex-1 truncate">
                  {w.branch} <span className="text-xs text-muted">{w.path}</span>
                </span>
                <IconButton label={t("projset.worktrees.remove", { branch: w.branch ?? "" })} onClick={() => setRemoving({ folder: w })}>
                  <Trash2 aria-hidden />
                </IconButton>
              </li>
            ))}
          </ul>
        </section>
        <div className="flex items-center gap-2 border-t border-border pt-4">
          <Button variant="ghost" title={t("projset.archive.hint")} onClick={() => void api.projectArchive({ project_id: project.id, archived: true }).then(() => core.reloadProjects().then(onClose), (e) => setError(asApiError(e)))}>
            {t("projset.archive")}
          </Button>
          <span className="flex-1" />
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="primary" loading={busy && !removing} disabled={!access || !name.trim() || !teamOk}>
            {t("projset.save")}
          </Button>
        </div>
      </form>
      <ConfirmDialog
        open={!!removing}
        onOpenChange={(o) => !o && setRemoving(undefined)}
        busy={busy}
        title={`${t("projset.worktrees.remove", { branch: removing?.folder.branch ?? "" })}?`}
        body={removing?.work ? t("session.delete.work", { files: removing.work.params.files ?? "0", commits: removing.work.params.commits ?? "0" }) : t("session.delete.keeps")}
        confirm={t(removing?.work ? "session.delete.discard" : "chat.delete.confirm")}
        onConfirm={() => void remove()}
      />
    </Dialog>
  );
}
