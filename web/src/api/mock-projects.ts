import type {
  Agent,
  FileChange,
  ModelRef,
  Project,
  ProjectAccess,
  ProjectAccessSetParams,
  ProjectAgentsSetParams,
  ProjectArchiveParams,
  ProjectCreateParams,
  ProjectUpdateParams,
  PublishState,
  SessionCreated,
  SessionCreateParams,
  Team,
  TeamSetParams,
  Workspace,
  WorkspaceChanges,
  WorkspaceCommit,
  WorkspaceDiffParams,
  WorkspaceFinishParams,
  WorkspaceList,
  WorkspaceRemoveParams,
} from "./bindings";
import { err, type StudioHost } from "./mock-studio";

type Folder = { row: Workspace; files: (FileChange & { diff: string | null })[]; commits: WorkspaceCommit[]; uncommitted: number; published: PublishState | null };

/** What the projects half needs from the transport that owns the threads. */
export type ProjectsHost = Pick<StudioHost, "confirm" | "native" | "id" | "delay"> & {
  agents: () => Agent[];
  /** Opens an empty thread of a project session. */
  open: (t: { id: string; agent_id: string; project_id: string; workspace_id: string; branch?: string; direct: boolean; model: ModelRef | null }) => void;
  /** A turn runs in one of the folder's threads. */
  busy: (workspaceId: string) => boolean;
};

const DIFF = `@@ -2,7 +2,8 @@ export function total(cart: Cart) {
   const { promo, region } = cart;
   const net = subtotal(cart);
-  if (promo) {
-    return applyPromo(net, promo);
-  }
-  return addVat(net, region);
+  const gross = addVat(net, region);
+  return applyPromo(gross, promo);
 }
`;
const NEW = `@@ -0,0 +1,4 @@
+import { total } from "./total";
+
+const eu = ["DE", "FR", "NL", "ES"];
+describe.each(eu)("%s", (at) => {});
`;

/**
 * The project half of the simulated core (design M3 §5 and §6.5): projects, sessions, worktrees,
 * changes and the pull request, in the shapes of `bindings.ts`. Nothing here touches a disk or git.
 */
export class Projects {
  projects: Project[] = [];
  access = new Map<string, ProjectAccess>();
  teams = new Map<string, Team>();
  folders = new Map<string, Folder>();
  /** Projects whose folder is not a repository. */
  plain = new Set<string>();
  /** The next `workspace.finish` fails with this code. */
  finishError?: string;
  #host: ProjectsHost;
  #pr = 41;

  constructor(host: ProjectsHost) {
    this.#host = host;
  }

  add(id: string, name: string, root_path: string, agent_ids: string[] = []) {
    const p: Project = { id, name, description: null, root_path, created_at: new Date().toISOString(), archived_at: null, agent_ids, active_tasks: 0, pending_approvals: 0, failed_tasks: 0 };
    this.projects.push(p);
    this.access.set(id, { trusted: false, direct_ready: false, direct_exec: false });
    return p;
  }

  folder(project: string, branch: string | null, base = "main"): Folder {
    const row: Workspace = {
      id: this.#host.id("wsp"),
      project_id: project,
      worktree: branch !== null,
      path: branch ? `~/optimuslyss/worktrees/${this.#project(project).name}/${branch}` : this.#project(project).root_path,
      branch,
      base: branch && base,
      pr_number: null,
      pr_url: null,
    };
    const f: Folder = { row, files: [], commits: [], uncommitted: 0, published: null };
    this.folders.set(row.id, f);
    return f;
  }

  /** What an agent would leave behind: two files, one commit. */
  work(id: string) {
    const f = this.#folder(id);
    f.files = [
      { path: "src/checkout/total.ts", old_path: null, status: "modified", added: 2, removed: 4, diff: DIFF },
      { path: "src/checkout/total.test.ts", old_path: null, status: "added", added: 4, removed: 0, diff: NEW },
      { path: "public/recibo.png", old_path: null, status: "added", added: null, removed: null, diff: "" },
    ];
    if (f.row.worktree) {
      f.commits = [{ sha: "9f1c2ab34de5f60718293a4b5c6d7e8f90112233", subject: "fix(checkout): add VAT before the discount" }];
      f.published = "published";
    }
    f.uncommitted = 1;
  }

  #project(id: string) {
    const p = this.projects.find((x) => x.id === id);
    if (!p) throw err("not_found", { kind: "project" });
    return p;
  }

  #access(id: string) {
    const a = this.access.get(id);
    if (!a) throw err("not_found", { kind: "project" });
    return a;
  }

  #folder(id: string) {
    const f = this.folders.get(id);
    if (!f) throw err("not_found", { kind: "workspace" });
    return f;
  }

  async #ask() {
    if (!this.#host.native()) throw err("confirmation_unavailable");
    await this.#host.delay(1);
    if (!this.#host.confirm()) throw err("confirmation_cancelled");
  }

  #list(project: string) {
    return [...this.folders.values()].filter((f) => f.row.project_id === project);
  }

  async handle(method: string, params: unknown): Promise<unknown> {
    switch (method) {
      case "project.list":
        return { projects: [...this.projects].sort((a, b) => Number(!!a.archived_at) - Number(!!b.archived_at) || a.name.localeCompare(b.name)) };
      case "project.get":
        return this.#project((params as { project_id: string }).project_id);
      case "project.create": {
        const p = params as ProjectCreateParams;
        if (p.root_path === "~" || p.root_path === "/") throw err("project_folder_denied", { path: p.root_path, reason: "contém dados do app ou credenciais" });
        return this.add(this.#host.id("prj"), p.name.trim(), p.root_path);
      }
      case "project.update": {
        const p = params as ProjectUpdateParams;
        return Object.assign(this.#project(p.project_id), { name: p.name, description: p.description });
      }
      case "project.archive": {
        const p = params as ProjectArchiveParams;
        return Object.assign(this.#project(p.project_id), { archived_at: p.archived ? new Date().toISOString() : null });
      }
      case "project.agents_set": {
        const p = params as ProjectAgentsSetParams;
        if (p.agent_ids.some((id) => !this.#project(p.project_id).agent_ids.includes(id))) await this.#ask();
        return Object.assign(this.#project(p.project_id), { agent_ids: p.agent_ids });
      }
      case "project.access_get":
        return { ...this.#access((params as { project_id: string }).project_id) };
      case "project.access_set": {
        const p = params as ProjectAccessSetParams;
        const old = this.#access(p.project_id);
        if ((p.trusted && !old.trusted) || (p.direct_exec && !old.direct_exec && old.direct_ready)) await this.#ask();
        Object.assign(old, { trusted: p.trusted, direct_exec: p.direct_exec && old.direct_ready });
        return { ...old };
      }
      case "team.get":
        return { team: this.teams.get((params as { project_id: string }).project_id) ?? null };
      case "team.set": {
        const p = params as TeamSetParams;
        if (!p.members.length || p.members.some((m) => m.agent_id === p.coordinator_id)) throw err("invalid_params", { field: "members" });
        const team: Team = { id: this.teams.get(p.project_id)?.id ?? this.#host.id("tem"), ...p };
        this.teams.set(p.project_id, team);
        return { team };
      }
      case "workspace.list": {
        const { project_id } = params as { project_id: string };
        this.#project(project_id);
        const rows = this.#list(project_id).map((f) => ({ ...f.row }));
        return { workspaces: rows.sort((a, b) => Number(a.worktree) - Number(b.worktree)), branches: this.plain.has(project_id) ? null : ["main", "develop"] } satisfies WorkspaceList;
      }
      case "session.create":
        return this.#create(params as SessionCreateParams);
      case "workspace.changes": {
        const f = this.#folder((params as { workspace_id: string }).workspace_id);
        if (this.plain.has(f.row.project_id)) throw err("not_a_repository");
        const files = f.files.map(({ path, old_path, status, added, removed }) => ({ path, old_path, status, added, removed }));
        return { files, total: files.length, commits: f.commits, uncommitted: f.uncommitted, published: f.commits.length ? f.published : null } satisfies WorkspaceChanges;
      }
      case "workspace.diff": {
        const { workspace_id, path } = params as WorkspaceDiffParams;
        const file = this.#folder(workspace_id).files.find((x) => x.path === path);
        if (!file) throw err("not_found", { kind: "file" });
        return { text: file.diff };
      }
      case "workspace.finish": {
        const p = params as WorkspaceFinishParams;
        const f = this.#folder(p.workspace_id);
        if (!f.commits.length) throw err("nothing_to_publish");
        if (this.finishError) throw err(this.finishError, { detail: "[rejected]", branch: f.row.branch ?? "" });
        await this.#ask();
        await this.#host.delay(8);
        if (f.row.pr_number === null) Object.assign(f.row, { pr_number: ++this.#pr, pr_url: `https://github.com/dona/site/pull/${this.#pr}` });
        return { ...f.row };
      }
      case "workspace.remove": {
        const p = params as WorkspaceRemoveParams;
        const f = this.#folder(p.workspace_id);
        if (this.#host.busy(p.workspace_id)) throw err("workspace_busy");
        if (f.uncommitted && !p.discard) throw err("workspace_has_work", { files: String(f.uncommitted), commits: "0" });
        if (f.uncommitted) await this.#ask();
        this.folders.delete(p.workspace_id);
        return {};
      }
      default:
        throw err("unknown_method", { method });
    }
  }

  async #create(p: SessionCreateParams): Promise<SessionCreated> {
    const project = this.#project(p.project_id);
    const access = this.#access(project.id);
    let agent: string;
    if (p.who.kind === "model") {
      agent = `agt_direct_${project.id}`;
      if (!access.direct_ready) {
        await this.#ask();
        Object.assign(access, { direct_ready: true, direct_exec: p.who.allow_commands });
      }
    } else {
      const leads = p.who.kind === "team" ? this.teams.get(project.id)?.coordinator_id : p.who.agent_id;
      if (!leads) throw err("project_needs_team");
      agent = leads;
      if (!project.agent_ids.includes(agent)) {
        await this.#ask();
        project.agent_ids = [...project.agent_ids, agent];
      }
    }
    const { place } = p;
    let folder: Folder;
    if (place.kind === "existing") folder = this.#folder(place.workspace_id);
    else if (place.kind === "root") folder = this.#list(project.id).find((f) => !f.row.worktree) ?? this.folder(project.id, null);
    else {
      if (/^-|\.\.|\s|\/$/.test(place.branch) || !place.branch) throw err("invalid_params", { field: "branch" });
      if (place.branch === "main" || this.#list(project.id).some((f) => f.row.branch === place.branch)) throw err("branch_exists", { branch: place.branch });
      folder = this.folder(project.id, place.branch, place.base);
    }
    const thread = this.#host.id("thr");
    this.#host.open({
      id: thread,
      agent_id: agent,
      project_id: project.id,
      workspace_id: folder.row.id,
      branch: folder.row.branch ?? undefined,
      direct: p.who.kind === "model",
      model: p.who.kind === "model" ? p.who.model : (this.#host.agents().find((a) => a.id === agent)?.model ?? null),
    });
    return { thread_id: thread, agent_id: agent, workspace: { ...folder.row } };
  }
}
