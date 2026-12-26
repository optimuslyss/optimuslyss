import { useEffect, useState } from "react";
import type { ApiError, ModelRef, Project, ProjectAccess, SessionPlace, SessionWho, WorkspaceList } from "../../api/bindings";
import { asApiError, sortAgents, useCore, usableModels } from "../../core/core";
import { errorText, useT } from "../../i18n";
import { usePrefs } from "../../lib/prefs";
import { navigate, routePath } from "../../lib/router";
import { Button } from "../../components/ui/button";
import { Dialog } from "../../components/ui/dialog";
import { Field, Input, inputClass } from "../../components/ui/field";
import { Banner, Skeleton } from "../../components/ui/misc";
import { Segmented } from "../../components/ui/segmented";
import { AgentChip } from "../chat/AgentPicker";
import { ModelPicker } from "../chat/ModelPicker";
import { getLastModel, sessionModels, setLastModel } from "../chat/session";

type Where = SessionPlace["kind"];
type Who = SessionWho["kind"];

/** "Nova sessão" of a project (design M3 5.2): where it works and who answers. */
export function NewSessionDialog({ project, onClose, onSettings }: { project: Project; onClose: () => void; onSettings: () => void }) {
  const t = useT();
  const { lang } = usePrefs();
  const core = useCore();
  const { api } = core;
  const [info, setInfo] = useState<{ folders: WorkspaceList; access: ProjectAccess }>();
  const [chosenWhere, setWhere] = useState<Where>();
  const [branch, setBranch] = useState("");
  const [chosenBase, setBase] = useState<string>();
  const [existing, setExisting] = useState<string>();
  const [who, setWho] = useState<Who>("model");
  const [chosenModel, setModel] = useState<ModelRef>();
  const [picker, setPicker] = useState(false);
  const [agentId, setAgentId] = useState<string>();
  const [agentPicker, setAgentPicker] = useState(false);
  const [allow, setAllow] = useState(true);
  const [exec, setExec] = useState<{ id: string; on: boolean }>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ApiError>();

  useEffect(() => {
    Promise.all([api.workspaceList({ project_id: project.id }), api.projectAccessGet({ project_id: project.id })]).then(
      ([folders, access]) => setInfo({ folders, access }),
      (e) => setError(asApiError(e)),
    );
  }, [api, project.id]);

  const branches = info?.folders.branches;
  const worktrees = info?.folders.workspaces.filter((w) => w.worktree) ?? [];
  const where: Where = branches?.length ? (chosenWhere ?? "new") : "root";
  const base = chosenBase ?? branches?.[0] ?? "";
  const usable = usableModels(core);
  const model = chosenModel ?? usable.map((u) => ({ provider_id: u.provider.id, model_id: u.model.id })).find((r) => r.model_id === getLastModel()?.model_id) ?? (usable[0] && { provider_id: usable[0].provider.id, model_id: usable[0].model.id });
  const bots = sortAgents((core.agents ?? []).filter((a) => !a.archived_at), lang);
  const bot = bots.find((a) => a.id === agentId) ?? bots.find((a) => project.agent_ids.includes(a.id)) ?? bots[0];
  const team = core.teams[project.id];
  const leader = team && core.agents?.find((a) => a.id === team.coordinator_id);
  const root = info?.folders.workspaces.find((w) => !w.worktree);
  const rootBusy = where === "root" && !!root && !!core.threads?.some((th) => th.workspace_id === root.id && th.busy);

  // A bot with commands off cannot commit: said before the session is made (design M3 5.3).
  const speaker = who === "bot" ? bot : who === "team" ? leader : undefined;
  useEffect(() => {
    if (!speaker) return;
    const { id } = speaker;
    api.agentGrantsGet({ agent_id: id }).then((g) => setExec({ id, on: g.exec.enabled }), () => {});
  }, [api, speaker]);
  const noCommands = speaker && exec?.id === speaker.id && !exec.on;

  const worktree = existing ?? worktrees[0]?.id;
  const place: SessionPlace | undefined =
    where === "new" ? (branch.trim() ? { kind: "new", branch: branch.trim(), base } : undefined) : where === "existing" ? (worktree ? { kind: "existing", workspace_id: worktree } : undefined) : { kind: "root" };
  const speaks: SessionWho | undefined =
    who === "model" ? (model ? { kind: "model", model, allow_commands: allow } : undefined) : who === "bot" ? (bot ? { kind: "bot", agent_id: bot.id } : undefined) : team ? { kind: "team" } : undefined;

  async function create() {
    if (!info || !place || !speaks) return;
    setBusy(true);
    setError(undefined);
    try {
      const s = await api.sessionCreate({ project_id: project.id, place, who: speaks });
      if (speaks.kind === "model") {
        sessionModels.set(s.thread_id, speaks.model);
        setLastModel(speaks.model);
      }
      await Promise.all([core.reloadThreads(), core.reloadProjects()]);
      onClose();
      navigate({ page: "chat", id: s.thread_id });
      setTimeout(() => document.getElementById("composer")?.focus(), 0);
    } catch (e) {
      setError(asApiError(e));
      setBusy(false);
    }
  }

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={t("session.new", { project: project.name })} busy={busy}>
      <form
        className="flex flex-col gap-5"
        onSubmit={(e) => {
          e.preventDefault();
          void create();
        }}
      >
        {error && error.code !== "confirmation_cancelled" && <Banner tone="danger">{errorText(t, error)}</Banner>}
        {!info ? (
          !error && (
            <div className="flex flex-col gap-3">
              <Skeleton className="h-8" />
              <Skeleton className="h-8 w-2/3" />
            </div>
          )
        ) : (
          <>
            <div className="flex flex-col gap-3">
              {branches?.length ? (
                <Segmented
                  label={t("session.where")}
                  name="session-where"
                  value={where}
                  onChange={setWhere}
                  options={[
                    { id: "new", label: t("session.where.new") },
                    { id: "existing", label: t("session.where.existing"), disabled: !worktrees.length },
                    { id: "root", label: t("session.where.root") },
                  ]}
                />
              ) : (
                <Banner tone="info" live={false}>
                  {t(branches ? "session.noCommit" : "session.noGit")}
                </Banner>
              )}
              {where === "new" && (
                <div className="grid grid-cols-[1fr_10rem] gap-3">
                  <Field label={t("session.branch")}>
                    {(p) => <Input {...p} value={branch} spellCheck={false} autoCapitalize="none" placeholder={t("session.branch.placeholder")} onChange={(e) => setBranch(e.target.value.replace(/\s/g, "-"))} />}
                  </Field>
                  <Field label={t("session.base")}>
                    {(p) => (
                      <select {...p} value={base} onChange={(e) => setBase(e.target.value)} className={inputClass}>
                        {branches?.map((b) => (
                          <option key={b}>{b}</option>
                        ))}
                      </select>
                    )}
                  </Field>
                </div>
              )}
              {where === "existing" && (
                <Field label={t("session.worktree")}>
                  {(p) => (
                    <select {...p} value={worktree} onChange={(e) => setExisting(e.target.value)} className={inputClass}>
                      {worktrees.map((w) => (
                        <option key={w.id} value={w.id}>
                          {w.branch}
                        </option>
                      ))}
                    </select>
                  )}
                </Field>
              )}
              {rootBusy && (
                <Banner tone="warning" live={false}>
                  {t("session.rootBusy")}
                </Banner>
              )}
            </div>
            <div className="flex flex-col items-start gap-3">
              <Segmented
                label={t("session.who")}
                name="session-who"
                value={who}
                onChange={setWho}
                options={(["model", "bot", "team"] as const).map((id) => ({ id, label: t(`session.who.${id}`) }))}
              />
              {who === "model" && (
                <>
                  <ModelPicker value={model ?? null} onChange={setModel} open={picker} onOpenChange={setPicker} side="bottom" />
                  {!info.access.direct_ready && (
                    <label className="flex items-start gap-2">
                      <input type="checkbox" checked={allow} onChange={(e) => setAllow(e.target.checked)} className="mt-0.5 size-4 accent-primary" />
                      <span className="flex flex-col">
                        {t("session.allowCommands")}
                        <span className="text-xs text-muted">{t("session.allowCommands.hint")}</span>
                      </span>
                    </label>
                  )}
                </>
              )}
              {who === "bot" && <AgentChip agent={bot} agents={bots} fixed={false} open={agentPicker} onOpenChange={setAgentPicker} onChange={setAgentId} />}
              {who === "team" &&
                (team && leader ? (
                  <p>{t("session.teamLed", { team: team.name, name: leader.name })}</p>
                ) : (
                  <Banner tone="info" live={false} className="w-full" actions={<Button size="sm" onClick={onSettings}>{t("projset.title")}</Button>}>
                    {t("session.noTeam")}
                  </Banner>
                ))}
              {noCommands && (
                <Banner
                  tone="warning"
                  live={false}
                  className="w-full"
                  actions={
                    <a href={`#${routePath({ page: "agents", id: speaker.id, tab: "permissions" })}`} onClick={onClose} className="text-sm font-medium text-primary underline underline-offset-2">
                      {t("session.botPermissions")}
                    </a>
                  }
                >
                  {t("session.botNoCommands", { name: speaker.name })}
                </Banner>
              )}
            </div>
          </>
        )}
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="primary" loading={busy} disabled={!info || !place || !speaks}>
            {t(busy ? "session.creating" : "session.create")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
