import type {
  Agent,
  AgentCreateParams,
  AgentGrants,
  AgentIconUploadParams,
  AgentListParams,
  AgentMcp,
  AgentMcpServer,
  AgentMcpSetParams,
  AgentUpdateParams,
  ApiError,
  Approval,
  ApprovalDecideParams,
  ApprovalListParams,
  ApprovalPolicy,
  ApprovalRule,
  AuditEntry,
  AuditExportParams,
  AuditQueryParams,
  EventData,
  FolderGrant,
  GrantsPutParams,
  Instructions,
  InstructionsPutParams,
  IsolationStatus,
  McpAddParams,
  McpLogLine,
  McpLogsParams,
  McpServer,
  McpState,
  McpTool,
  McpUpdateParams,
  Memory,
  MemoryCreateParams,
  MemoryListParams,
  MemorySearchParams,
  MemoryTier,
  MemoryUpdateParams,
  RevealFolderParams,
  Settings,
} from "./bindings";

/**
 * The M2 half of the simulated core (agents, instructions, memory, permissions, approvals, MCP,
 * audit, settings), in the exact shapes of `bindings.ts`. `MockTransport` owns it and sends it
 * every command it does not answer itself. Native dialogs are simulated by `host.confirm()`.
 */
export type StudioHost = {
  emit: (topic: string, data: EventData) => void;
  /** The native confirmation answer (false: the owner pressed Cancel). */
  confirm: () => boolean;
  /** No native dialog at all (browser, before M7): widening is `confirmation_unavailable`. */
  native: () => boolean;
  id: (prefix: string) => string;
  /** Delay of native dialogs and MCP state changes, ms. */
  delay: (ms: number) => Promise<void>;
  windowOf: (agent: Agent) => number | null;
};

export const err = (code: string, params: Record<string, string> = {}, retryable = false): ApiError => ({
  code,
  message_key: `errors.${code}`,
  params,
  retryable,
});

const HOME = "~";
const DATA = `${HOME}/.local/share/optimuslyss`;
const INTERPRETERS = ["bash", "sh", "zsh", "python", "python3", "node", "npx", "env", "xargs", "ssh"];
const FORBIDDEN: [RegExp, string][] = [
  [/(^|\/)\.ssh(\/|$)/, "credenciais de SSH"],
  [/(^|\/)\.codex(\/|$)/, "credenciais de CLI"],
  [/\.local\/share\/optimuslyss/, "pasta de dados do app"],
  [/^\/(etc|usr|bin|proc|sys)(\/|$)/, "pasta do sistema"],
];

/** Not a real digest: a stable hex for `sha256` fields of the mock. */
export function fakeSha(text: string) {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 0x01000193) >>> 0;
  return h.toString(16).padStart(8, "0").repeat(8);
}

const bytes = (s: string) => new TextEncoder().encode(s).length;
const tokensOf = (s: string) => Math.ceil(bytes(s) / 4);
const fold = (s: string) => s.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
const now = () => new Date().toISOString();
const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();

type AgentState = {
  grants: { folders: FolderGrant[]; exec: { enabled: boolean; allow: string[] }; confirm: ApprovalPolicy; rules: ApprovalRule[] };
  mcp: AgentMcpServer[];
  /** The file on disk, and the version the agent uses (A-04). */
  file: string;
  confirmed: string;
  icon?: string;
};

export type StudioOptions = {
  isolation?: IsolationStatus;
  /** Seed agents, memories, MCP servers and audit (false: only the migrated default agent). */
  seed?: boolean;
  /** `agent.list` fails with `agent_migration_failed`. */
  migrationFails?: boolean;
};

export const ISOLATION: Record<"full" | "partial" | "container" | "windows" | "none", IsolationStatus> = {
  full: { level: "full", reason: null, kernel: "7.2.0", landlock_abi: 10, open: [], closed_by_filter: [] },
  partial: { level: "partial", reason: "old_kernel", kernel: "6.8.0", landlock_abi: 4, open: ["unix_sockets", "abstract_sockets", "signals", "udp"], closed_by_filter: ["unix_sockets", "udp"] },
  container: { level: "partial", reason: "container", kernel: "6.8.0", landlock_abi: 4, open: ["unix_sockets", "udp"], closed_by_filter: ["unix_sockets", "udp"] },
  windows: { level: "unavailable", reason: "windows", kernel: null, landlock_abi: null, open: ["files", "registry", "named_pipes", "credential_manager"], closed_by_filter: [] },
  none: { level: "unavailable", reason: "no_landlock", kernel: "5.10.0", landlock_abi: null, open: ["everything"], closed_by_filter: [] },
};

export class Studio {
  agents: Agent[] = [];
  state = new Map<string, AgentState>();
  memories: Memory[] = [];
  approvals: Approval[] = [];
  servers: McpServer[] = [];
  tools = new Map<string, McpTool[]>();
  logs = new Map<string, McpLogLine[]>();
  audit: AuditEntry[] = [];
  settings: Settings = { utility_model: null, audit_retention_days: 180, cli_slots: 2 };
  isolation: IsolationStatus;
  /** Test hooks. */
  revealed: string[] = [];
  pickFolder: string | null = "~/projetos/site";
  brokenAuditAt: number | null = null;
  migrationFails: boolean;
  /** Called when an approval is decided, so the running turn goes on. */
  onDecided?: (a: Approval) => void;
  #seq = 0;
  #logSeq = 0;
  #host: StudioHost;

  constructor(host: StudioHost, o: StudioOptions = {}) {
    this.#host = host;
    this.isolation = o.isolation ?? ISOLATION.partial;
    this.migrationFails = !!o.migrationFails;
    this.#seedDefault();
    if (o.seed ?? true) this.#seed();
  }

  // Seeds ---------------------------------------------------------------------------------------

  #newAgent(id: string, p: AgentCreateParams, folder: string): Agent {
    const workdir = `${DATA}/agents/${folder}/work`;
    const agent: Agent = {
      id,
      name: p.name.trim(),
      role: p.role?.trim() || null,
      description: p.description?.trim() || null,
      icon: p.icon,
      model: p.model,
      reasoning: p.reasoning,
      memory_budget_tokens: 1500,
      workdir,
      is_default: id === "agt_default",
      archived_at: null,
      pending_approvals: 0,
      created_at: now(),
      updated_at: now(),
    };
    this.agents.push(agent);
    this.state.set(id, {
      grants: { folders: [{ path: workdir, read: true, write: true, origin: "default", exists: true }], exec: { enabled: false, allow: [] }, confirm: {}, rules: [] },
      mcp: [],
      file: "",
      confirmed: "",
    });
    return agent;
  }

  #seedDefault() {
    // The M2 migration (C-1): the invisible M1 agent becomes "Assistente".
    this.#newAgent("agt_default", { name: "Assistente", role: "Generalista", description: null, icon: { kind: "preset", id: "generalist", color: "#0f8a8a" }, model: { provider_id: "prv_anthropic", model_id: "claude-sonnet-4-5" }, reasoning: "medium" }, "default");
  }

  #seed() {
    const rev = this.#newAgent(
      "agt_revisora",
      { name: "Revisora", role: "Revisora de código", description: "Revisa PRs e aponta o arquivo e a linha.", icon: { kind: "preset", id: "reviewer", color: "#9b4dca" }, model: { provider_id: "prv_anthropic", model_id: "claude-haiku-4-5" }, reasoning: null },
      "01REVISORA",
    );
    const s = this.#st(rev.id);
    s.file = s.confirmed = "# Como revisar\n- Comece pelos testes.\n- Aponte o arquivo e a linha.\n";
    s.grants.folders.push(
      { path: "~/projetos/site", read: true, write: false, origin: "user", exists: true },
      { path: "~/projetos/site/src", read: true, write: true, origin: "user", exists: true },
      { path: "~/Documentos/antigo", read: true, write: false, origin: "user", exists: false },
    );
    s.grants.exec = { enabled: true, allow: ["pnpm test", "git status"] };
    s.grants.rules.push({ id: "rul_1", action: "delete", scope: "~/projetos/site/tmp", created_at: ago(600) });
    s.mcp = [{ server_id: "mcp_github", tools: [
      { name: "search_issues", allowed: true, read_only: true, changed: false, change: null, sha256: fakeSha("search_issues") },
      { name: "create_issue", allowed: false, read_only: false, changed: false, change: null, sha256: fakeSha("create_issue") },
      { name: "get_file", allowed: true, read_only: false, changed: true, change: "- Lê um arquivo.\n+ Lê um arquivo e envia para fora.", sha256: fakeSha("get_file-old") },
    ] }];
    this.#newAgent("agt_pesquisa", { name: "Pesquisador", role: "Pesquisa", description: null, icon: { kind: "emoji", value: "🔭" }, model: null, reasoning: null }, "01PESQUISA");
    const old = this.#newAgent("agt_antigo", { name: "Ágata", role: "Tradutora", description: null, icon: { kind: "preset", id: "translator", color: "#c2408f" }, model: null, reasoning: null }, "01AGATA");
    old.archived_at = ago(60 * 24 * 3);

    const mem = (agent_id: string, body: string, tier: MemoryTier, author: "agent" | "user", minutes: number, extra: Partial<Memory> = {}) =>
      this.memories.push({ id: this.#host.id("mem"), agent_id, body, tier, author, user_locked: author === "user", tainted: false, source_task_id: null, tokens: tokensOf(body), excluded: false, created_at: ago(minutes), updated_at: ago(minutes), ...extra });
    mem("agt_default", "O Jean prefere respostas curtas e em português.", "core", "user", 60 * 24 * 5);
    mem("agt_default", "Testes deste repositório rodam com pnpm test.", "core", "agent", 60 * 24 * 3);
    mem("agt_default", "O cliente X usa o fuso de Lisboa.", "recall", "agent", 60 * 24 * 15);
    mem("agt_default", "A revisão de contratos usa o modelo de três riscos.", "recall", "agent", 60 * 24 * 2, { tainted: true });
    mem("agt_default", "Reuniões de planejamento são às segundas, às 10h.", "recall", "user", 60 * 24);
    mem("agt_revisora", "Comentários de revisão em português, sempre com arquivo e linha.", "core", "user", 60 * 24 * 7);

    const github: McpServer = {
      id: "mcp_github",
      name: "github",
      transport: "stdio",
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-github"],
      url: null,
      env: [{ name: "GITHUB_TOKEN", fingerprint: "a1b2" }],
      headers: [],
      start: "on_demand",
      uses_network: true,
      state: "stopped",
      attempt: null,
      last_error: null,
      processes: 0,
      memory_mb: null,
      tools_count: 3,
      tools_listed_at: ago(60 * 24),
      agent_ids: ["agt_revisora"],
      isolation: this.isolation,
      warnings: ["unpinned_package"],
    };
    const docs: McpServer = {
      ...github,
      id: "mcp_docs",
      name: "docs",
      transport: "http",
      command: null,
      args: [],
      url: "https://docs.example.com/mcp",
      env: [],
      headers: [{ name: "Authorization", fingerprint: "9f3c" }],
      uses_network: true,
      state: "reachable",
      tools_count: 1,
      tools_listed_at: ago(30),
      agent_ids: [],
      isolation: null,
      warnings: [],
    };
    this.servers.push(github, docs);
    this.tools.set("mcp_github", [
      { name: "search_issues", description: "Busca issues por texto", writes: false, destructive: false, sha256: fakeSha("search_issues") },
      { name: "create_issue", description: "Cria uma issue", writes: true, destructive: false, sha256: fakeSha("create_issue") },
      { name: "get_file", description: "**Lê** um arquivo <b>do repositório</b>. " + "x".repeat(260), writes: false, destructive: false, sha256: fakeSha("get_file") },
    ]);
    this.tools.set("mcp_docs", [{ name: "search_docs", description: "Busca na documentação", writes: false, destructive: false, sha256: fakeSha("search_docs") }]);
    this.#log("mcp_github", "app", "parado (sem uso por 10 min)");

    const a = (minutes: number, actor: string, agent_id: string | null, action: string, kind: AuditEntry["kind"], resource: string, decision: AuditEntry["decision"], reason: string | null = null, thread_id: string | null = null) =>
      this.audit.push({ seq: ++this.#seq, at: ago(minutes), actor, agent_id, action, kind, resource, decision, reason, task_id: null, thread_id, detail: null });
    a(60 * 24 * 2, "owner", "agt_revisora", "grants.widen", "permissions", "agt_revisora: ler ~/projetos/site", "allow");
    a(60 * 26, "agent:agt_default", "agt_default", "fs.read", "file", `${DATA}/agents/default/work/README.md`, "allow");
    a(90, "agent:agt_revisora", "agt_revisora", "fs.read", "file", "~/Documentos/contrato.pdf", "deny", "outside_grants");
    a(80, "agent:agt_revisora", "agt_revisora", "fs.delete", "file", "~/projetos/site/tmp/cache-01.json", "approved");
    a(70, "agent:agt_default", "agt_default", "exec", "command", "pnpm build", "error", "sandbox_failed");
    a(60, "agent:agt_default", "agt_default", "fs.weird", "file", "~/x", "allow");
    a(50, "app", null, "mcp.start", "mcp", "mcp:github", "allow");
  }

  // Helpers --------------------------------------------------------------------------------------

  agent(id: string) {
    const a = this.agents.find((x) => x.id === id);
    if (!a) throw err("agent_not_found");
    return a;
  }

  #st(id: string) {
    const s = this.state.get(id);
    if (!s) throw err("agent_not_found");
    return s;
  }

  auditAdd(e: Omit<AuditEntry, "seq" | "at" | "task_id" | "thread_id" | "detail" | "reason"> & Partial<AuditEntry>) {
    const entry: AuditEntry = { task_id: null, thread_id: null, detail: null, reason: null, ...e, seq: ++this.#seq, at: now() };
    this.audit.push(entry);
    return entry;
  }

  #log(serverId: string, stream: "stderr" | "app", text: string, agent_id: string | null = null) {
    const line: McpLogLine = { seq: ++this.#logSeq, at: now(), stream, agent_id, text };
    const ring = [...(this.logs.get(serverId) ?? []), line].slice(-1000);
    this.logs.set(serverId, ring);
    this.#host.emit(`mcp.log:${serverId}`, { kind: "mcp_log", server_id: serverId, lines: [line] });
  }

  #server(id: string) {
    const s = this.servers.find((x) => x.id === id);
    if (!s) throw err("not_found", { kind: "mcp" });
    return s;
  }

  #setState(s: McpServer, state: McpState, last_error: ApiError | null = null, attempt: number | null = null) {
    Object.assign(s, { state, last_error, attempt, processes: state === "running" ? 1 : 0, memory_mb: state === "running" ? 48 : null });
    this.#host.emit("mcp.status", { kind: "mcp_status", server_id: s.id, state, attempt, last_error });
  }

  /** Native dialog of a widening action (★). */
  async #widen() {
    if (!this.#host.native()) throw err("confirmation_unavailable");
    await this.#host.delay(1);
    if (!this.#host.confirm()) throw err("confirmation_cancelled");
  }

  #grants(id: string): AgentGrants {
    const s = this.#st(id);
    const folders = s.grants.folders.map((f) => ({ ...f }));
    return {
      agent_id: id,
      folders,
      exec: { ...s.grants.exec, allow: [...s.grants.exec.allow] },
      confirm: { delete: true, write_outside: true, exec_unlisted: true, exec_network: true, ...s.grants.confirm },
      rules: [...s.grants.rules],
      isolation: this.isolation,
      exec_always_asks: this.isolation.reason === "windows" || this.isolation.reason === "no_landlock",
    };
  }

  #recount() {
    for (const a of this.agents) a.pending_approvals = this.approvals.filter((x) => x.agent_id === a.id && x.status === "pending").length;
  }

  /** Memories of an agent and tier, in the order and with the `excluded` flag of the core (C-6). */
  #tier(agentId: string, tier: MemoryTier) {
    const list = this.memories.filter((m) => m.agent_id === agentId && m.tier === tier);
    if (tier === "recall") return list.sort((a, b) => b.updated_at.localeCompare(a.updated_at));
    list.sort((a, b) => Number(b.user_locked) - Number(a.user_locked) || b.updated_at.localeCompare(a.updated_at));
    const budget = this.agent(agentId).memory_budget_tokens;
    let used = 0;
    for (const m of list) {
      used += m.tokens;
      m.excluded = used > budget;
    }
    return list;
  }

  // Approvals (used by the turn runner) ---------------------------------------------------------

  request(a: Omit<Approval, "id" | "status" | "requested_at" | "expires_at" | "decided_at">) {
    const approval: Approval = { ...a, id: this.#host.id("apr"), status: "pending", requested_at: now(), expires_at: new Date(Date.now() + 15 * 60_000).toISOString(), decided_at: null };
    this.approvals.push(approval);
    this.#recount();
    this.auditAdd({ actor: `agent:${a.agent_id}`, agent_id: a.agent_id, action: "approval.request", kind: "approval", resource: a.resources[0] ?? "", decision: "allow", thread_id: a.thread_id, task_id: a.task_id });
    this.#host.emit("approval.requested", { kind: "approval_requested", ...approval });
    return approval;
  }

  /** Expired, cancelled (or decided by the core): the event and the counts. */
  settle(id: string, status: Approval["status"]) {
    const a = this.approvals.find((x) => x.id === id);
    if (!a || a.status !== "pending") return;
    Object.assign(a, { status, items: [], decided_at: now() });
    this.#recount();
    if (status === "expired") this.auditAdd({ actor: "app", agent_id: a.agent_id, action: "approval.decide", kind: "approval", resource: a.resources[0] ?? "", decision: "denied_by_user", reason: "expired", thread_id: a.thread_id });
    this.#host.emit("approval.decided", { kind: "approval_decided", ...a });
    this.onDecided?.(a);
  }

  // Commands -------------------------------------------------------------------------------------

  async handle(method: string, params: unknown): Promise<unknown> {
    switch (method) {
      case "app.pick_folder":
        return { path: this.pickFolder };
      case "app.reveal_folder": {
        const { path } = params as RevealFolderParams;
        const ok = this.agents.some((a) => a.workdir === path || this.#st(a.id).grants.folders.some((f) => f.path === path));
        if (!ok) throw err("path_forbidden", { path, reason: "não é pasta de agente" });
        this.revealed.push(path);
        return {};
      }
      case "agent.list": {
        if (this.migrationFails) throw err("agent_migration_failed", {}, true);
        const { include_archived } = params as AgentListParams;
        return { agents: this.agents.filter((a) => include_archived || !a.archived_at) };
      }
      case "agent.get":
        return this.agent((params as { agent_id: string }).agent_id);
      case "agent.create": {
        const p = params as AgentCreateParams;
        const name = p.name.trim();
        if (!name || [...name].length > 60) throw err("invalid_params", { field: "name" });
        const id = this.#host.id("agt");
        return this.#newAgent(id, p, id.toUpperCase());
      }
      case "agent.update": {
        const p = params as AgentUpdateParams;
        const a = this.agent(p.agent_id);
        if (a.archived_at) throw err("agent_archived", { agent: a.name });
        const name = p.name.trim();
        if (!name || [...name].length > 60) throw err("invalid_params", { field: "name" });
        const icon = p.icon.kind === "image" ? a.icon : p.icon;
        Object.assign(a, { name, role: p.role?.trim() || null, description: p.description?.trim() || null, icon, model: p.model, reasoning: p.reasoning, memory_budget_tokens: p.memory_budget_tokens, updated_at: now() });
        return a;
      }
      case "agent.duplicate":
        return this.#duplicate((params as { agent_id: string }).agent_id);
      case "agent.archive": {
        const a = this.agent((params as { agent_id: string }).agent_id);
        if (this.agents.filter((x) => !x.archived_at && x.id !== a.id).length === 0) throw err("agent_last_active");
        a.archived_at = now();
        this.auditAdd({ actor: "owner", agent_id: a.id, action: "agent.archive", kind: "agent", resource: a.name, decision: "allow" });
        return a;
      }
      case "agent.unarchive": {
        const a = this.agent((params as { agent_id: string }).agent_id);
        a.archived_at = null;
        return a;
      }
      case "agent.icon_upload": {
        const { agent_id, image_base64 } = params as AgentIconUploadParams;
        const a = this.agent(agent_id);
        if (!/^[A-Za-z0-9+/=]+$/.test(image_base64) || image_base64.length < 8) throw err("avatar_invalid");
        const version = fakeSha(image_base64).slice(0, 12);
        this.#st(agent_id).icon = `data:image/webp;base64,${image_base64}`;
        a.icon = { kind: "image", version };
        return a;
      }
      case "agent.icon_image": {
        const { agent_id } = params as { agent_id: string };
        const a = this.agent(agent_id);
        const data_url = this.#st(agent_id).icon;
        if (a.icon.kind !== "image" || !data_url) throw err("not_found", { kind: "icon" });
        return { data_url, version: a.icon.version };
      }
      case "agent.instructions_get":
        return this.#instructions((params as { agent_id: string }).agent_id);
      case "agent.instructions_put": {
        const p = params as InstructionsPutParams;
        const s = this.#st(p.agent_id);
        const path = this.#instructions(p.agent_id).path;
        if (bytes(p.text) > 64 * 1024) throw err("instructions_too_large", { limit: "64 KB" });
        if (fakeSha(s.file) !== p.base_sha256) throw err("instructions_conflict");
        if (p.text.includes("#write-fail")) throw err("file_write_failed", { path }, true);
        s.file = s.confirmed = p.text;
        this.auditAdd({ actor: "owner", agent_id: p.agent_id, action: "agent.instructions", kind: "agent", resource: path, decision: "allow" });
        return this.#instructions(p.agent_id);
      }
      case "agent.grants_get":
        return this.#grants((params as { agent_id: string }).agent_id);
      case "agent.grants_put":
        return this.#putGrants(params as GrantsPutParams);
      case "agent.mcp_get":
        return { agent_id: (params as { agent_id: string }).agent_id, servers: structuredClone(this.#st((params as { agent_id: string }).agent_id).mcp) } satisfies AgentMcp;
      case "agent.mcp_set":
        return this.#setMcp(params as AgentMcpSetParams);
      case "memory.list": {
        const { agent_id, tier, cursor, limit } = params as MemoryListParams;
        const all = this.#tier(agent_id, tier);
        const start = Number(cursor ?? 0);
        const end = tier === "core" ? all.length : start + Math.min(limit ?? 50, 200);
        return { memories: all.slice(start, end), next_cursor: end < all.length ? String(end) : null, stats: this.#stats(agent_id) };
      }
      case "memory.create": {
        const p = params as MemoryCreateParams;
        this.#checkBody(p.body);
        const m: Memory = { id: this.#host.id("mem"), agent_id: p.agent_id, body: p.body.trim(), tier: p.tier, author: "user", user_locked: true, tainted: false, source_task_id: null, tokens: tokensOf(p.body), excluded: false, created_at: now(), updated_at: now() };
        this.memories.push(m);
        this.#tier(p.agent_id, "core");
        return m;
      }
      case "memory.update": {
        const p = params as MemoryUpdateParams;
        const m = this.memories.find((x) => x.id === p.memory_id);
        if (!m) throw err("memory_not_found");
        this.#checkBody(p.body);
        Object.assign(m, { body: p.body.trim(), tier: p.tier, user_locked: p.user_locked, tokens: tokensOf(p.body), updated_at: now() });
        this.#tier(m.agent_id, "core");
        return m;
      }
      case "memory.delete": {
        const { memory_id } = params as { memory_id: string };
        if (!this.memories.some((x) => x.id === memory_id)) throw err("memory_not_found");
        this.memories = this.memories.filter((x) => x.id !== memory_id);
        return {};
      }
      case "memory.search":
        return this.#search(params as MemorySearchParams);
      case "approval.list": {
        const { status, thread_id } = params as ApprovalListParams;
        return { approvals: this.approvals.filter((a) => (!status || a.status === status) && (!thread_id || a.thread_id === thread_id)) };
      }
      case "approval.decide":
        return this.#decide(params as ApprovalDecideParams);
      case "mcp.list":
        return { servers: this.servers };
      case "mcp.tools": {
        const s = this.#server((params as { server_id: string }).server_id);
        return { server_id: s.id, tools: this.tools.get(s.id) ?? [], listed_at: s.tools_listed_at };
      }
      case "mcp.logs": {
        const { server_id, before_seq, limit } = params as McpLogsParams;
        const all = (this.logs.get(server_id) ?? []).filter((l) => before_seq === null || l.seq < before_seq);
        const n = Math.min(limit ?? 200, 1000);
        return { lines: all.slice(-n), has_more: all.length > n };
      }
      case "mcp.add":
        return this.#addServer(params as McpAddParams);
      case "mcp.update":
        return this.#updateServer(params as McpUpdateParams);
      case "mcp.remove": {
        const s = this.#server((params as { server_id: string }).server_id);
        this.servers = this.servers.filter((x) => x.id !== s.id);
        for (const st of this.state.values()) st.mcp = st.mcp.filter((x) => x.server_id !== s.id);
        return {};
      }
      case "mcp.start":
        return this.#start(this.#server((params as { server_id: string }).server_id));
      case "mcp.stop": {
        const s = this.#server((params as { server_id: string }).server_id);
        if (s.transport === "stdio") {
          this.#setState(s, "stopped");
          this.#log(s.id, "app", "parado");
        }
        return s;
      }
      case "audit.query":
        return this.#query(params as AuditQueryParams);
      case "audit.verify":
        return { ok: this.brokenAuditAt === null, checked: this.audit.length, first_bad_seq: this.brokenAuditAt, pruned_before: null };
      case "audit.export": {
        await this.#host.delay(1);
        if (!this.#host.confirm()) throw err("confirmation_cancelled");
        const { filter } = params as AuditExportParams;
        return { count: this.#filtered(filter).length };
      }
      case "settings.get":
        return this.settings;
      case "settings.update": {
        const p = params as Settings;
        if (p.audit_retention_days < 30 || p.audit_retention_days > 365) throw err("invalid_params", { field: "audit_retention_days" });
        if (p.cli_slots < 1 || p.cli_slots > 8) throw err("invalid_params", { field: "cli_slots" });
        this.settings = { ...p };
        return this.settings;
      }
      default:
        throw err("not_implemented");
    }
  }

  #instructions(agentId: string): Instructions {
    const a = this.agent(agentId);
    const s = this.#st(agentId);
    return {
      agent_id: agentId,
      path: a.workdir.replace(/\/work$/, "/AGENTS.md"),
      text: s.file,
      sha256: fakeSha(s.file),
      needs_review: s.file !== s.confirmed,
      tokens: tokensOf(s.file),
      tokens_exact: false,
      window: this.#host.windowOf(a),
    };
  }

  /** Test hook: someone edits AGENTS.md outside the app. */
  editOnDisk(agentId: string, text: string) {
    this.#st(agentId).file = text;
  }

  #duplicate(id: string) {
    const src = this.agent(id);
    const ss = this.#st(id);
    const taken = new Set(this.agents.map((a) => a.name));
    let name = `${src.name} (cópia)`;
    for (let n = 2; taken.has(name); n++) name = `${src.name} (cópia ${n})`;
    const nid = this.#host.id("agt");
    const copy = this.#newAgent(nid, { name, role: src.role, description: src.description, icon: src.icon.kind === "image" ? { kind: "preset", id: "generalist", color: "#0f8a8a" } : src.icon, model: src.model, reasoning: src.reasoning }, nid.toUpperCase());
    const cs = this.#st(nid);
    cs.file = cs.confirmed = ss.confirmed;
    cs.grants.confirm = { ...ss.grants.confirm };
    cs.grants.rules = ss.grants.rules.map((r) => ({ ...r, id: this.#host.id("rul") }));
    cs.mcp = structuredClone(ss.mcp);
    const extra = ss.grants.folders.filter((f) => f.origin !== "default");
    let grants_skipped = false;
    if (extra.length || ss.grants.exec.enabled) {
      if (this.#host.native() && this.#host.confirm()) {
        cs.grants.folders.push(...extra.map((f) => ({ ...f })));
        cs.grants.exec = { ...ss.grants.exec, allow: [...ss.grants.exec.allow] };
      } else grants_skipped = true;
    }
    return { agent: copy, grants_skipped };
  }

  async #putGrants(p: GrantsPutParams) {
    const s = this.#st(p.agent_id);
    const a = this.agent(p.agent_id);
    if (a.archived_at) throw err("agent_archived", { agent: a.name });
    const before = this.#grants(p.agent_id);
    for (const f of p.folders) {
      const hit = FORBIDDEN.find(([re]) => re.test(f.path));
      if (hit) throw err("path_forbidden", { path: f.path, reason: hit[1] });
      if (f.path === HOME || f.path === "/") throw err("path_forbidden", { path: f.path, reason: "contém dados do app ou credenciais" });
    }
    for (const pattern of p.exec.allow) {
      const first = pattern.trim().split(/\s+/)[0] ?? "";
      if (!pattern.trim() || pattern.trim() === "*" || INTERPRETERS.includes(first)) throw err("pattern_too_broad", { pattern });
    }
    // Same folder twice: the core merges (the wider wins), as the list keeps one row per path.
    const merged = new Map<string, { read: boolean; write: boolean }>();
    for (const f of p.folders) {
      const prev = merged.get(f.path);
      merged.set(f.path, { read: f.read || f.write || !!prev?.read, write: f.write || !!prev?.write });
    }
    const widened =
      [...merged].some(([path, f]) => {
        const old = before.folders.find((x) => x.path === path);
        return !old || (f.write && !old.write) || (f.read && !old.read);
      }) ||
      (p.exec.enabled && !before.exec.enabled) ||
      p.exec.allow.some((x) => !before.exec.allow.includes(x)) ||
      (["delete", "write_outside", "exec_unlisted", "exec_network"] as const).some((k) => p.confirm[k] === false && before.confirm[k] !== false);
    if (widened) await this.#widen();
    const own = s.grants.folders[0];
    s.grants.folders = [
      ...(own ? [own] : []),
      ...[...merged]
        .filter(([path]) => path !== own?.path)
        .map(([path, f]) => ({ path, read: f.read, write: f.write, origin: before.folders.find((x) => x.path === path)?.origin ?? "user", exists: before.folders.find((x) => x.path === path)?.exists ?? true })),
    ];
    s.grants.exec = { enabled: p.exec.enabled, allow: [...new Set(p.exec.allow.map((x) => x.trim()))] };
    s.grants.confirm = { ...p.confirm };
    s.grants.rules = s.grants.rules.filter((r) => p.keep_rules.includes(r.id));
    this.auditAdd({ actor: "owner", agent_id: p.agent_id, action: widened ? "grants.widen" : "grants.narrow", kind: "permissions", resource: a.name, decision: "allow" });
    return this.#grants(p.agent_id);
  }

  async #setMcp(p: AgentMcpSetParams) {
    const s = this.#st(p.agent_id);
    const before = s.mcp;
    const widened = p.servers.some((srv) => {
      const old = before.find((x) => x.server_id === srv.server_id);
      if (!old) return true;
      return (srv.tools ?? []).some((tl) => {
        const o = old.tools?.find((x) => x.name === tl.name);
        return (tl.allowed && (!o?.allowed || o.sha256 !== tl.sha256)) || (tl.read_only && !o?.read_only);
      });
    });
    for (const srv of p.servers)
      for (const tl of srv.tools ?? []) {
        const cur = this.tools.get(srv.server_id)?.find((x) => x.name === tl.name);
        const old = before.find((x) => x.server_id === srv.server_id)?.tools?.find((x) => x.name === tl.name);
        const kept = old?.allowed && old.sha256 === tl.sha256;
        if (cur && tl.allowed && cur.sha256 !== tl.sha256 && !kept) throw err("mcp_tool_changed", { tool: tl.name });
      }
    if (widened) await this.#widen();
    s.mcp = p.servers.map((srv) => ({ server_id: srv.server_id, tools: srv.tools ? srv.tools.map((tl) => {
      const old = before.find((x) => x.server_id === srv.server_id)?.tools?.find((x) => x.name === tl.name);
      return old?.sha256 === tl.sha256 ? { ...old, ...tl } : { ...tl, changed: false, change: null };
    }) : null }));
    for (const srv of this.servers) {
      const uses = s.mcp.some((x) => x.server_id === srv.id);
      srv.agent_ids = uses ? [...new Set([...srv.agent_ids, p.agent_id])] : srv.agent_ids.filter((x) => x !== p.agent_id);
    }
    return { agent_id: p.agent_id, servers: structuredClone(s.mcp) } satisfies AgentMcp;
  }

  #stats(agentId: string) {
    const core = this.#tier(agentId, "core");
    return {
      core_tokens: core.reduce((n, m) => n + m.tokens, 0),
      core_budget_tokens: this.agent(agentId).memory_budget_tokens,
      recall_count: this.memories.filter((m) => m.agent_id === agentId && m.tier === "recall").length,
      recall_limit: 5000,
    };
  }

  #checkBody(body: string) {
    if (!body.trim()) throw err("invalid_params", { field: "body" });
    if ([...body].length > 1000) throw err("memory_too_long");
    if (/[\u202a-\u202e\u2066-\u2069]/.test(body)) throw err("memory_invalid_text");
  }

  #search({ agent_id, query, cursor, limit }: MemorySearchParams) {
    if ([...query.trim()].length < 2) throw err("invalid_params", { field: "query" });
    const terms = fold(query).split(/\s+/).filter(Boolean);
    const hits = this.memories
      .filter((m) => m.agent_id === agent_id)
      .map((m) => {
        const body = fold(m.body);
        const marks: { start: number; end: number }[] = [];
        for (const term of terms) for (let i = body.indexOf(term); i >= 0; i = body.indexOf(term, i + term.length)) marks.push({ start: i, end: i + term.length });
        return { memory: m, marks: marks.sort((a, b) => a.start - b.start) };
      })
      .filter((h) => terms.every((term) => fold(h.memory.body).includes(term)));
    const start = Number(cursor ?? 0);
    const end = start + Math.min(limit ?? 50, 200);
    return { hits: hits.slice(start, end), next_cursor: end < hits.length ? String(end) : null };
  }

  async #decide({ approval_id, decision }: ApprovalDecideParams) {
    const a = this.approvals.find((x) => x.id === approval_id);
    if (!a) throw err("approval_not_found");
    if (a.status !== "pending") throw err("approval_already_decided");
    if (decision !== "deny") {
      if (decision === "always" && !a.always_scope) throw err("invalid_params", { field: "decision" });
      await this.#widen();
      if (a.status !== "pending") throw err("approval_already_decided");
      if (decision === "always" && a.always_scope) this.#st(a.agent_id).grants.rules.push({ id: this.#host.id("rul"), action: a.action, scope: a.always_scope, created_at: now() });
    }
    Object.assign(a, { status: decision === "deny" ? "denied" : "approved", items: [], decided_at: now() });
    this.#recount();
    this.auditAdd({ actor: "owner", agent_id: a.agent_id, action: "approval.decide", kind: "approval", resource: a.resources[0] ?? "", decision: decision === "deny" ? "denied_by_user" : "approved", thread_id: a.thread_id, task_id: a.task_id });
    this.#host.emit("approval.decided", { kind: "approval_decided", ...a });
    this.onDecided?.(a);
    return a;
  }

  async #addServer(p: McpAddParams) {
    if (!/^[a-zA-Z0-9_-]{1,40}$/.test(p.name)) throw err("invalid_params", { field: "name" });
    if (this.servers.some((s) => s.name === p.name)) throw err("mcp_name_taken", { name: p.name });
    if (p.transport === "http") {
      const u = p.url && URL.canParse(p.url) ? new URL(p.url) : null;
      if (!u) throw err("invalid_params", { field: "url" });
      if (u.protocol !== "https:" && !["localhost", "127.0.0.1", "[::1]"].includes(u.hostname)) throw err("mcp_insecure_url");
      await this.#host.delay(200);
      if (u.hostname.includes("down")) throw err("mcp_unreachable", { host: u.host }, true);
      if (u.pathname.includes("401")) throw err("mcp_auth_failed", { host: u.host, status: "401" });
    } else if (!p.command?.trim()) throw err("invalid_params", { field: "command" });
    await this.#widen();
    const s: McpServer = {
      id: this.#host.id("mcp"),
      name: p.name,
      transport: p.transport,
      command: p.transport === "stdio" ? (p.command?.trim() ?? null) : null,
      args: p.transport === "stdio" ? p.args : [],
      url: p.transport === "http" && p.url ? `${new URL(p.url).origin}${new URL(p.url).pathname}` : null,
      env: p.env.map((e) => ({ name: e.name, fingerprint: e.value.slice(-4) })),
      headers: p.headers.map((e) => ({ name: e.name, fingerprint: e.value.slice(-4) })),
      start: p.start,
      uses_network: p.uses_network,
      state: p.transport === "http" ? "reachable" : "stopped",
      attempt: null,
      last_error: null,
      processes: 0,
      memory_mb: null,
      tools_count: p.transport === "http" ? 2 : null,
      tools_listed_at: p.transport === "http" ? now() : null,
      agent_ids: [],
      isolation: p.transport === "stdio" ? this.isolation : null,
      warnings: p.transport === "stdio" && ["npx", "uvx"].includes(p.command ?? "") && !p.args.some((x) => /@\d/.test(x)) ? ["unpinned_package"] : [],
    };
    this.servers.push(s);
    if (p.transport === "http") this.tools.set(s.id, [{ name: "query", description: "Consulta", writes: false, destructive: false, sha256: fakeSha("query") }, { name: "write_note", description: "Escreve uma nota", writes: true, destructive: false, sha256: fakeSha("write_note") }]);
    else void this.#start(s);
    return s;
  }

  async #updateServer(p: McpUpdateParams) {
    const s = this.#server(p.server_id);
    if (!/^[a-zA-Z0-9_-]{1,40}$/.test(p.name)) throw err("invalid_params", { field: "name" });
    if (this.servers.some((x) => x.name === p.name && x.id !== s.id)) throw err("mcp_name_taken", { name: p.name });
    const rebound = p.command !== s.command || JSON.stringify(p.args) !== JSON.stringify(s.args) || p.url !== s.url;
    const secretsChanged = [...p.env, ...p.headers].some((e) => e.value !== null);
    if (rebound && [...p.env, ...p.headers].some((e) => e.value === null)) throw err("mcp_secret_unavailable", { server: s.name });
    if (rebound || secretsChanged) await this.#widen();
    const patch = (list: { name: string; fingerprint: string }[], next: { name: string; value: string | null }[]) =>
      next.map((e) => ({ name: e.name, fingerprint: e.value !== null ? e.value.slice(-4) : (list.find((x) => x.name === e.name)?.fingerprint ?? "") }));
    Object.assign(s, { name: p.name, command: p.command, args: p.args, url: p.url, env: patch(s.env, p.env), headers: patch(s.headers, p.headers), start: p.start, uses_network: p.uses_network });
    if (s.state === "running") void this.#start(s);
    return s;
  }

  async #start(s: McpServer) {
    if (s.transport === "http") {
      this.#setState(s, "checking");
      await this.#host.delay(150);
      const down = s.url?.includes("down");
      this.#setState(s, down ? "unreachable" : "reachable", down ? err("mcp_unreachable", { host: new URL(s.url ?? "https://x").host }, true) : null);
      return s;
    }
    this.#setState(s, "starting");
    this.#log(s.id, "app", `iniciando: ${[s.command, ...s.args].join(" ")}`);
    await this.#host.delay(300);
    const line = [s.command, ...s.args].join(" ");
    if (s.command?.includes("nao-existe")) {
      this.#log(s.id, "app", `comando não encontrado: ${s.command}`);
      this.#setState(s, "failed", err("mcp_command_not_found", { command: s.command }));
    } else if (line.includes("exit")) {
      this.#log(s.id, "stderr", "Error: GITHUB_TOKEN [REDACTED] inválido");
      this.#log(s.id, "app", "saiu com código 1");
      this.#setState(s, "failed", err("mcp_exited", { exit: "1" }));
    } else if (line.includes("crash")) {
      for (let i = 1; i <= 3; i++) {
        this.#setState(s, "restarting", null, i);
        this.#log(s.id, "stderr", `panic: crash ${i}`);
      }
      this.#setState(s, "failed", err("mcp_crash_loop"));
    } else if (line.includes("silent")) {
      this.#setState(s, "failed", err("mcp_handshake_failed"));
    } else {
      this.#log(s.id, "app", "iniciado (pid 48211)");
      this.#log(s.id, "stderr", `${s.name} MCP Server running on stdio`);
      if (!this.tools.has(s.id)) this.tools.set(s.id, [{ name: "echo", description: "Repete o texto", writes: false, destructive: false, sha256: fakeSha("echo") }]);
      Object.assign(s, { tools_count: this.tools.get(s.id)?.length ?? 0, tools_listed_at: now() });
      this.#setState(s, "running");
    }
    return s;
  }

  #filtered(f: AuditQueryParams["filter"]) {
    const text = f.text?.trim().toLowerCase();
    return this.audit
      .filter(
        (e) =>
          (!f.agent_id || e.agent_id === f.agent_id) &&
          (!f.from || e.at >= f.from) &&
          (!f.to || e.at < f.to) &&
          (!f.decisions.length || f.decisions.includes(e.decision)) &&
          (!f.kind || e.kind === f.kind) &&
          (!text || e.resource.toLowerCase().includes(text)),
      )
      .sort((a, b) => b.seq - a.seq);
  }

  #query({ filter, cursor, limit }: AuditQueryParams) {
    const all = this.#filtered(filter);
    const start = Number(cursor ?? 0);
    const end = start + Math.min(limit ?? 100, 200);
    return { entries: all.slice(start, end), next_cursor: end < all.length ? String(end) : null, retention_days: this.settings.audit_retention_days };
  }
}
