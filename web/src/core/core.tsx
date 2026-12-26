import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type {
  AddApiKeyParams,
  SlotUsage,
  TaskStatus,
  Vendor,
  Agent,
  Approval,
  ApiError,
  CatalogStatus,
  commands,
  CoreEvent,
  LocalEndpoint,
  Model,
  ModelList,
  ModelRef,
  Project,
  Provider,
  Team,
  ThreadSummary,
  VaultStatus,
} from "../api/bindings";
import { EventBus } from "./events";
import { pendingTurns } from "./pending";
import { StreamStore } from "./stream";
import { getPrefs } from "../lib/prefs";

export type Api = ReturnType<typeof commands>;

export const TOPICS = [
  "task.stream",
  "task.updated",
  "usage.recorded",
  "provider.status",
  "vault.status",
  "approval.requested",
  "approval.decided",
  "mcp.status",
  "mcp.log",
  "memory.changed",
  "thread.context",
  "slot.usage",
];
const BOOT_TIMEOUT_MS = 10_000;

export function asApiError(e: unknown): ApiError {
  if (e && typeof e === "object" && "code" in e && "message_key" in e) return e as ApiError;
  return { code: "unknown", message_key: "errors.unknown", params: {}, retryable: true };
}

/** A turn not finished yet: running, or waiting for an approval, a slot or the quota. */
export function isActive(status: TaskStatus | undefined | null) {
  return status === "running" || status === "queued" || status === "waiting_approval" || status === "waiting_slot" || status === "waiting_quota";
}

export type Boot = { phase: "connecting" } | { phase: "failed"; code: string } | { phase: "ready" };

export type Core = {
  api: Api;
  bus: EventBus;
  streams: StreamStore;
  boot: Boot;
  vault?: VaultStatus;
  catalog?: CatalogStatus;
  providers?: Provider[];
  providersError?: ApiError;
  models: Record<string, ModelList | ApiError | undefined>;
  scanning: boolean;
  testing: string[];
  /** When each provider last passed or failed a test in this session (design §5.2 "testado às"). */
  testedAt: Record<string, string>;
  threads?: ThreadSummary[];
  threadsError?: ApiError;
  threadsMore: boolean;
  /** Every agent, archived ones too (the list footer, old chats). */
  agents?: Agent[];
  agentsError?: ApiError;
  /** Pending approvals, oldest first: section badge, window title, Ctrl+Shift+A (C-16). */
  pending: Approval[];
  /** Approvals seen in this session (requested, decided, listed), by id. */
  approvals: Record<string, Approval>;
  /** Running, limit and waiting agents per subscription (`slot.usage`, HUB-06). */
  slots: Partial<Record<Vendor, SlotUsage>>;
  /** Latest status of each task seen in this session (waiting states show while they last). */
  taskStatus: Record<string, TaskStatus>;
  /** Projects, archived ones too, and the group of each that has one. */
  projects?: Project[];
  projectsError?: ApiError;
  teams: Record<string, Team>;
  /** Chats whose last turn ended while they were not open (this session only). */
  unseen: Record<string, "done" | "failed">;
  /** The chat on screen: its end is seen as it happens. */
  setOpenThread: (id: string | undefined) => void;
  start: () => void;
  setVault: (v: VaultStatus) => void;
  reloadProviders: () => Promise<Provider[]>;
  loadModels: (providerId: string) => Promise<void>;
  scanLocal: (endpoint?: LocalEndpoint) => Promise<Provider[]>;
  testProvider: (id: string) => Promise<void>;
  addProvider: (p: AddApiKeyParams) => Promise<Provider>;
  removeProvider: (id: string) => Promise<void>;
  reloadThreads: () => Promise<void>;
  loadMoreThreads: () => Promise<void>;
  reloadAgents: () => Promise<Agent[]>;
  reloadProjects: () => Promise<void>;
  reloadApprovals: () => Promise<void>;
  /** Keeps approvals fetched by a screen (a thread's history) and their latest state. */
  rememberApprovals: (list: Approval[]) => void;
};

const Ctx = createContext<Core | null>(null);

export function useCore() {
  const c = useContext(Ctx);
  if (!c) throw new Error("useCore outside CoreProvider");
  return c;
}

/** Runs `handler` for every core event while mounted; the latest handler is always used. */
export function useCoreEvent(handler: (e: CoreEvent) => void) {
  const { bus } = useCore();
  const ref = useRef(handler);
  useEffect(() => {
    ref.current = handler;
  });
  useEffect(() => bus.on((e) => ref.current(e)), [bus]);
}

/** A provider whose models can be used in a chat right now. */
export function isUsable(p: Provider) {
  return p.status === "connected";
}

export type ModelChoice = { provider: Provider; model: Model };

/** Active agents first in the user's collation; archived ones are filtered by the caller. */
export function sortAgents(list: Agent[], lang: string) {
  const c = new Intl.Collator(lang, { sensitivity: "base" });
  return [...list].sort((a, b) => c.compare(a.name, b.name));
}

/** Usable models, grouped in provider order. */
export function usableModels(core: Pick<Core, "providers" | "models">): ModelChoice[] {
  const out: ModelChoice[] = [];
  for (const provider of core.providers ?? []) {
    const list = core.models[provider.id];
    if (!isUsable(provider) || !list || !("models" in list)) continue;
    for (const model of list.models) out.push({ provider, model });
  }
  return out;
}

export function findModel(core: Pick<Core, "providers" | "models">, ref: ModelRef | null | undefined) {
  if (!ref) return undefined;
  const provider = core.providers?.find((p) => p.id === ref.provider_id);
  const list = core.models[ref.provider_id];
  const model = list && "models" in list ? list.models.find((m) => m.id === ref.model_id) : undefined;
  return { provider, model };
}

export function CoreProvider({ api, children }: { api: Api; children: ReactNode }) {
  const bus = useMemo(() => new EventBus(), []);
  const streams = useMemo(() => new StreamStore(), []);
  const [boot, setBoot] = useState<Boot>({ phase: "connecting" });
  const [vault, setVaultState] = useState<VaultStatus>();
  const [catalog, setCatalog] = useState<CatalogStatus>();
  const [providers, setProviders] = useState<Provider[]>();
  const [providersError, setProvidersError] = useState<ApiError>();
  const [models, setModels] = useState<Record<string, ModelList | ApiError | undefined>>({});
  const [scanning, setScanning] = useState(false);
  const [testing, setTesting] = useState<string[]>([]);
  const [testedAt, setTestedAt] = useState<Record<string, string>>({});
  const [threads, setThreads] = useState<ThreadSummary[]>();
  const [threadsError, setThreadsError] = useState<ApiError>();
  const [threadsCursor, setThreadsCursor] = useState<string | null>(null);
  const [agents, setAgents] = useState<Agent[]>();
  const [agentsError, setAgentsError] = useState<ApiError>();
  const [approvals, setApprovals] = useState<Record<string, Approval>>({});
  const [slots, setSlots] = useState<Partial<Record<Vendor, SlotUsage>>>({});
  const [taskStatus, setTaskStatus] = useState<Record<string, TaskStatus>>({});
  const modelsRef = useRef(models);
  useEffect(() => {
    modelsRef.current = models;
  }, [models]);

  const loadModels = useCallback(
    async (id: string) => {
      try {
        const list = await api.modelList({ provider_id: id });
        setModels((m) => ({ ...m, [id]: list }));
      } catch (e) {
        setModels((m) => ({ ...m, [id]: asApiError(e) }));
      }
    },
    [api],
  );

  const reloadProviders = useCallback(async () => {
    try {
      const { providers } = await api.providerList({});
      setProviders(providers);
      setProvidersError(undefined);
      await Promise.all(providers.filter((p) => isUsable(p) && !modelsRef.current[p.id]).map((p) => loadModels(p.id)));
      return providers;
    } catch (e) {
      setProvidersError(asApiError(e));
      return [];
    }
  }, [api, loadModels]);

  const scanLocal = useCallback(
    async (endpoint?: LocalEndpoint) => {
      setScanning(true);
      try {
        const { providers: found } = await api.providerDetectLocal({ endpoint: endpoint ?? null });
        // A rescan may change the models of a server that was already known.
        await Promise.all(found.map((p) => loadModels(p.id)));
        await reloadProviders();
        return found;
      } finally {
        setScanning(false);
      }
    },
    [api, loadModels, reloadProviders],
  );

  const [projects, setProjects] = useState<Project[]>();
  const [projectsError, setProjectsError] = useState<ApiError>();
  const [teams, setTeams] = useState<Record<string, Team>>({});
  const [unseen, setUnseen] = useState<Record<string, "done" | "failed">>({});
  const openThread = useRef<string | undefined>(undefined);

  const reloadProjects = useCallback(async () => {
    try {
      const list = (await api.projectList({})).projects;
      const found = await Promise.all(list.map((p) => api.teamGet({ project_id: p.id }).then((r) => [p.id, r.team] as const, () => [p.id, null] as const)));
      setProjects(list);
      setTeams(Object.fromEntries(found.flatMap(([id, team]) => (team ? [[id, team]] : []))));
      setProjectsError(undefined);
    } catch (e) {
      setProjectsError(asApiError(e));
    }
  }, [api]);

  const setOpenThread = useCallback((id: string | undefined) => {
    openThread.current = id;
    if (id) setUnseen((m) => (id in m ? Object.fromEntries(Object.entries(m).filter(([k]) => k !== id)) : m));
  }, []);

  const reloadThreads = useCallback(async () => {
    try {
      const page = await api.threadList({ cursor: null, limit: 50 });
      setThreads(page.threads);
      setThreadsCursor(page.next_cursor);
      setThreadsError(undefined);
    } catch (e) {
      setThreadsError(asApiError(e));
    }
  }, [api]);

  const loadMoreThreads = useCallback(async () => {
    if (!threadsCursor) return;
    try {
      const page = await api.threadList({ cursor: threadsCursor, limit: 50 });
      setThreads((t) => [...(t ?? []), ...page.threads.filter((x) => !t?.some((y) => y.id === x.id))]);
      setThreadsCursor(page.next_cursor);
    } catch (e) {
      setThreadsError(asApiError(e));
    }
  }, [api, threadsCursor]);

  const reloadAgents = useCallback(async () => {
    try {
      const { agents } = await api.agentList({ include_archived: true });
      setAgents(agents);
      setAgentsError(undefined);
      return agents;
    } catch (e) {
      setAgentsError(asApiError(e));
      return [];
    }
  }, [api]);

  const rememberApprovals = useCallback((list: Approval[]) => {
    if (list.length) setApprovals((m) => ({ ...m, ...Object.fromEntries(list.map((a) => [a.id, a])) }));
  }, []);

  const reloadApprovals = useCallback(async () => {
    try {
      const { approvals: list } = await api.approvalList({ status: "pending", thread_id: null });
      // A pending one that is no longer listed was decided while the window missed the event.
      setApprovals((m) => {
        const next = { ...m };
        for (const a of Object.values(next)) if (a.status === "pending" && !list.some((x) => x.id === a.id)) next[a.id] = { ...a, status: "expired" };
        for (const a of list) next[a.id] = a;
        return next;
      });
    } catch {
      // The badge just stays as it was; the next event or reload fixes it.
    }
  }, [api]);

  const loadData = useCallback(async () => {
    api.catalogStatus({}).then(setCatalog, () => {});
    await Promise.all([reloadProviders().then(() => scanLocal().catch(() => [])), reloadThreads(), reloadAgents(), reloadApprovals(), reloadProjects()]);
  }, [api, reloadProviders, scanLocal, reloadThreads, reloadAgents, reloadApprovals, reloadProjects]);

  const vaultOpen = useRef(false);
  const setVault = useCallback(
    (v: VaultStatus) => {
      setVaultState(v);
      if (!vaultOpen.current && (v.state === "unlocked" || v.state === "key_lost")) {
        vaultOpen.current = true;
        void loadData();
      }
    },
    [loadData],
  );

  const start = useCallback(async () => {
    setBoot({ phase: "connecting" });
    try {
      const timeout = new Promise<never>((_, reject) => setTimeout(() => reject({ code: "timeout", message_key: "errors.timeout", params: {}, retryable: true }), BOOT_TIMEOUT_MS));
      // `locale` names the M1 default agent on migration and the native dialogs (plan D-M2-3).
      await Promise.race([api.appHello({ protocol_version: 1, client: "web", locale: getPrefs().lang }), timeout]);
      await api.appSubscribe({ topics: TOPICS }, bus.receive);
      setBoot({ phase: "ready" });
      setVault(await api.vaultStatus({}));
    } catch (e) {
      setBoot({ phase: "failed", code: asApiError(e).code });
    }
  }, [api, bus, setVault]);

  const testProvider = useCallback(
    async (id: string) => {
      setTesting((t) => [...t, id]);
      try {
        const p = await api.providerTest({ provider_id: id });
        setTestedAt((x) => ({ ...x, [id]: new Date().toISOString() }));
        setProviders((list) => list?.map((x) => (x.id === id ? p : x)));
        if (isUsable(p)) await loadModels(id);
      } catch {
        await reloadProviders();
      } finally {
        setTesting((t) => t.filter((x) => x !== id));
      }
    },
    [api, loadModels, reloadProviders],
  );

  const addProvider = useCallback(
    async (params: AddApiKeyParams) => {
      const p = await api.providerAddApiKey(params);
      setTestedAt((x) => ({ ...x, [p.id]: new Date().toISOString() }));
      await loadModels(p.id);
      await reloadProviders();
      return p;
    },
    [api, loadModels, reloadProviders],
  );

  const removeProvider = useCallback(
    async (id: string) => {
      await api.providerRemove({ provider_id: id });
      setModels((m) => ({ ...m, [id]: undefined }));
      await reloadProviders();
    },
    [api, reloadProviders],
  );

  useEffect(() => bus.on(streams.receive), [bus, streams]);

  useEffect(
    () =>
      bus.onGap((topic) => {
        if (topic.startsWith("task.stream:")) streams.markGap(topic.slice("task.stream:".length));
        else if (topic === "provider.status") void reloadProviders();
        else if (topic === "task.updated") void reloadThreads();
        else if (topic === "vault.status") api.vaultStatus({}).then(setVault, () => {});
        else if (topic.startsWith("approval.")) void reloadApprovals();
      }),
    [api, bus, streams, reloadProviders, reloadThreads, setVault, reloadApprovals],
  );

  useEffect(
    () =>
      bus.on((e) => {
        const d = e.data;
        if (d.kind === "provider_status") {
          setProviders((list) => list?.map((p) => (p.id === d.provider_id ? { ...p, status: d.status, status_detail: d.detail } : p)));
          if (d.status === "connected" && !modelsRef.current[d.provider_id]) void loadModels(d.provider_id);
        } else if (d.kind === "slot_usage") {
          setSlots((m) => ({ ...m, [d.vendor]: d }));
        } else if (d.kind === "task_updated" && isActive(d.status)) {
          setTaskStatus((m) => ({ ...m, [d.task_id]: d.status }));
        } else if (d.kind === "task_updated") {
          setTaskStatus((m) => ({ ...m, [d.task_id]: d.status }));
          const end = d.status === "done" || d.status === "failed" ? d.status : undefined;
          if (end && openThread.current !== d.thread_id) setUnseen((m) => ({ ...m, [d.thread_id]: end }));
          void reloadThreads();
          bus.forget(`task.stream:${d.task_id}`);
          // A reply on screen cleans up after reloading its history; nobody else will.
          if (!streams.watched(d.task_id)) {
            streams.forget(d.task_id);
            pendingTurns.delete(d.task_id);
          }
        } else if (d.kind === "vault_status") {
          setVault({ state: d.state, source: d.source });
        } else if (d.kind === "approval_requested" || d.kind === "approval_decided") {
          const approval: Approval = d;
          setApprovals((m) => ({ ...m, [approval.id]: approval }));
          // Agents and threads carry the pending counts (list dots).
          void reloadThreads();
          void reloadAgents();
        }
      }),
    [bus, streams, loadModels, reloadThreads, setVault, reloadAgents],
  );

  const started = useRef(false);
  useEffect(() => {
    if (started.current) return;
    started.current = true;
    void start();
  }, [start]);

  const value: Core = {
    api,
    bus,
    streams,
    boot,
    vault,
    catalog,
    providers,
    providersError,
    models,
    scanning,
    testing,
    testedAt,
    threads,
    threadsError,
    threadsMore: threadsCursor !== null,
    agents,
    agentsError,
    pending: Object.values(approvals)
      .filter((a) => a.status === "pending")
      .sort((a, b) => a.requested_at.localeCompare(b.requested_at)),
    approvals,
    slots,
    taskStatus,
    projects,
    projectsError,
    teams,
    unseen,
    setOpenThread,
    reloadProjects,
    start: () => void start(),
    setVault,
    reloadProviders,
    loadModels,
    scanLocal,
    testProvider,
    addProvider,
    removeProvider,
    reloadThreads,
    loadMoreThreads,
    reloadAgents,
    reloadApprovals,
    rememberApprovals,
  };
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}
