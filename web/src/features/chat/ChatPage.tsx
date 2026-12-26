import { lazy, Suspense, useCallback, useEffect, useReducer, useRef, useState, type ReactNode } from "react";
import { ArrowDown, ArrowUp, FileDiff, FoldVertical, GitBranch, GitPullRequest } from "lucide-react";
import type { ApiError, Message, ModelRef, ReasoningEffort, ThreadContext, Workspace } from "../../api/bindings";
import { asApiError, findModel, isActive, isUsable, useCore, useCoreEvent, usableModels } from "../../core/core";
import { errorText, useT } from "../../i18n";
import { setPrefs, usePrefs } from "../../lib/prefs";
import { Logo } from "../../components/logo";
import { navigate } from "../../lib/router";
import { hasNoModels, vendorName } from "../../lib/vendor";
import { cn } from "../../lib/utils";
import { ContentHeader, ListLayout, useMedia } from "../../app/layout";
import { useShell, useTitle } from "../../app/shell-context";
import { Button } from "../../components/ui/button";
import { Banner, Hint, IconButton, Skeleton, useAnnouncer } from "../../components/ui/misc";
import { ExternalLink } from "../../components/external-link";
import { AgentAvatar } from "../../components/agent-avatar";
import { AgentChip } from "./AgentPicker";
import { agentOf, defaultAgent, focusApproval } from "./ApprovalCard";
import { Composer } from "./Composer";
import { AgentMessage, levelText, useModelName, UserMessage, type ErrorAction } from "./MessageView";
import { ModelPicker, ReasoningPicker } from "./ModelPicker";
import { Onboarding } from "./Onboarding";
import { pendingTurns, withPending } from "../../core/pending";
import { getLastAgent, getLastModel, nextView, sessionModels, setLastAgent, setLastModel } from "./session";
import { ThreadList } from "./ThreadList";

// Only project sessions need them.
const ChangesPanel = lazy(() => import("../projects/ChangesPanel").then((m) => ({ default: m.ChangesPanel })));
const FinishDialog = lazy(() => import("../projects/FinishDialog").then((m) => ({ default: m.FinishDialog })));

const same = (a?: ModelRef | null, b?: ModelRef | null) => !!a && !!b && a.provider_id === b.provider_id && a.model_id === b.model_id;
const running = (m: Message) => isActive(m.turn?.status);
/** Window use per thread, from `thread.context` after each turn (design 5.6.1); kept across remounts. */
const contexts = new Map<string, ThreadContext>();

/** Is any Radix layer (dialog, menu, popover) open? Esc then belongs to it, not to "stop". */
function layerOpen() {
  return !!document.querySelector("[role=dialog], [role=alertdialog], [role=menu], [data-radix-popper-content-wrapper]");
}

export function ChatPage({ id }: { id?: string }) {
  const t = useT();
  const core = useCore();
  const { listMode, showChanges } = usePrefs();
  const wide = useMedia("(min-width: 1400px)");
  const { api, setOpenThread } = core;
  const thread = core.threads?.find((x) => x.id === id);
  const [found, setFound] = useState<Workspace>();
  const [covering, setCovering] = useState<string>();
  const [finishing, setFinishing] = useState(false);
  const [sent, setSent] = useState<{ thread: string; text: string }>();
  const workspace = found && found.id === thread?.workspace_id ? found : undefined;

  useEffect(() => {
    setOpenThread(id);
    return () => {
      setOpenThread(undefined);
      setCovering(undefined);
    };
  }, [id, setOpenThread]);

  const projectId = thread?.project_id;
  const workspaceId = thread?.workspace_id;
  const loadWorkspace = useCallback(() => {
    if (!projectId || !workspaceId) return;
    api.workspaceList({ project_id: projectId }).then((r) => setFound(r.workspaces.find((w) => w.id === workspaceId)), () => {});
  }, [api, projectId, workspaceId]);
  useEffect(loadWorkspace, [loadWorkspace]);

  if (!id && listMode === "bots" && usableModels(core).length === 0 && !core.threads?.length)
    return (
      <ListLayout list={<Logo className="m-auto size-14 text-muted" />} listTitle={t("chat.list.title")}>
        <ContentHeader />
        <Onboarding />
      </ListLayout>
    );
  // Side by side the panel follows the preference. In a narrower window it covers the chat, so it only opens on request.
  const changesOpen = wide ? showChanges : !!id && covering === id;
  const setChangesOpen = (open: boolean) => (wide ? setPrefs({ showChanges: open }) : setCovering(open ? id : undefined));
  const panel = changesOpen && workspace;
  return (
    <ListLayout list={<ThreadList active={id} />} listTitle={t("chat.list.title")}>
      <div className="flex min-h-0 flex-1">
        <div className={cn("flex min-w-0 flex-1 flex-col", panel && !wide && "hidden")}>
          <Conversation key={id ?? "new"} id={id} workspace={workspace} changesOpen={changesOpen} onChangesOpen={setChangesOpen} onFinish={() => setFinishing(true)} notice={sent && sent.thread === id ? sent.text : undefined} onNotice={() => setSent(undefined)} />
        </div>
        <Suspense>
          {panel && <ChangesPanel key={workspace.id} workspace={workspace} wide={wide} onClose={() => setChangesOpen(false)} />}
          {finishing && workspace && (
            <FinishDialog
              workspace={workspace}
              title={thread?.title || workspace.branch || ""}
              onClose={() => setFinishing(false)}
              onDone={(w) => {
                setFinishing(false);
                setFound(w);
                if (id) setSent({ thread: id, text: t(workspace.pr_number === w.pr_number ? "finish.sent" : "finish.done", { number: w.pr_number ?? "" }) });
              }}
            />
          )}
        </Suspense>
      </div>
    </ListLayout>
  );
}

function Conversation({
  id,
  workspace,
  changesOpen,
  onChangesOpen,
  onFinish,
  notice,
  onNotice,
}: {
  id?: string;
  /** The folder of a project session (design M3 5.4). */
  workspace?: Workspace;
  changesOpen: boolean;
  onChangesOpen: (open: boolean) => void;
  onFinish: () => void;
  notice?: string;
  onNotice: () => void;
}) {
  const t = useT();
  const prefs = usePrefs();
  const core = useCore();
  const shell = useShell();
  const name = useModelName();
  const [history, setHistory] = useState<Message[] | undefined>(id ? undefined : []);
  const [cursor, setCursor] = useState<string | null>(null);
  const [loadError, setLoadError] = useState<ApiError>();
  const [sendError, setSendError] = useState<ApiError>();
  const [chosen, setChosen] = useState<ModelRef | null>(null);
  const [chosenLevel, setChosenLevel] = useState<ReasoningEffort | null>(null);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [chosenAgent, setChosenAgent] = useState<string>();
  const [agentPickerOpen, setAgentPickerOpen] = useState(() => !id && !!nextView.pickAgent);
  const [context, setContext] = useState(() => (id ? contexts.get(id) : undefined));
  const [noUtility, setNoUtility] = useState(false);
  const [pillVisible, setPillVisible] = useState(false);
  const [resendOnPick, setResendOnPick] = useState<string>();
  const [hint, setHint] = useState<string>();
  const [tick, bump] = useReducer((x: number) => x + 1, 0);
  const scrollRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const [showJump, setShowJump] = useState(false);

  const usable = usableModels(core);
  const thread = core.threads?.find((x) => x.id === id);
  const agents = core.agents;
  const recentAgent = agents?.find((a) => a.id === (chosenAgent ?? getLastAgent()) && !a.archived_at);
  const agent = id ? (thread?.direct ? undefined : agentOf(agents, thread?.agent_id)) : (recentAgent ?? defaultAgent(agents));
  const project = core.projects?.find((p) => p.id === thread?.project_id);
  const pendingHere = core.pending.filter((a) => a.thread_id === id);
  void tick; // re-render when a pending turn is added
  const view = history ? withPending(history, id) : undefined;
  const lastTurn = [...(view ?? [])].reverse().find((m) => m.turn)?.turn;

  const past = id ? (lastTurn?.model ?? thread?.last_model) : undefined;
  const derived: ModelRef | null = past
    ? past
    : (() => {
        // A new chat starts with the agent's default model (design 5.10.1), then the last one used.
        const candidates = [id && sessionModels.get(id), agent?.model, getLastModel(), core.threads?.[0]?.last_model];
        const ok = candidates.find((c) => usable.some((u) => !!c && same({ provider_id: u.provider.id, model_id: u.model.id }, c)));
        const first = usable[0];
        return ok || (first ? { provider_id: first.provider.id, model_id: first.model.id } : null);
      })();
  const model = chosen ?? derived;
  const found = findModel(core, model);
  const levels = found?.model?.reasoning_levels ?? [];
  const derivedLevel = lastTurn && same(lastTurn.model, model) && lastTurn.reasoning && levels.includes(lastTurn.reasoning) ? lastTurn.reasoning : (found?.model?.default_reasoning ?? null);
  const level = chosenLevel && levels.includes(chosenLevel) ? chosenLevel : derivedLevel;
  const available = !!model && usable.some((u) => same({ provider_id: u.provider.id, model_id: u.model.id }, model));
  const busy = !!view?.some(running);

  const title = thread ? thread.title || thread.branch || t("list.untitled") : t("chat.newTitle");
  useTitle(title);

  useEffect(() => {
    delete nextView.pickAgent;
    if (id) return;
    const pick = () => {
      delete nextView.pickAgent;
      setAgentPickerOpen(true);
    };
    addEventListener("oly-pick-agent", pick);
    return () => removeEventListener("oly-pick-agent", pick);
  }, [id]);

  const [statusRef, announce] = useAnnouncer();
  const remember = core.rememberApprovals;
  const sending = useRef(false);

  const load = useCallback(async () => {
    if (!id) return;
    try {
      const page = await core.api.chatHistory({ thread_id: id, cursor: null, limit: 50 });
      // Turns that history already has as finished need no pending copy or stream buffer.
      for (const m of page.messages) {
        const task = m.turn && !running(m) ? m.turn.task_id : undefined;
        if (!task) continue;
        pendingTurns.delete(task);
        core.streams.forget(task);
        core.bus.forget(`task.stream:${task}`);
      }
      setHistory(page.messages);
      setCursor(page.next_cursor);
      setLoadError(undefined);
      // Approval cards of this chat, decided ones included (their one-line summary).
      core.api.approvalList({ status: null, thread_id: id }).then((r) => remember(r.approvals), () => {});
      return page.messages;
    } catch (e) {
      setLoadError(asApiError(e));
    }
  }, [core.api, core.streams, core.bus, remember, id]);

  useEffect(() => {
    // State is set in the promise callbacks, after the effect body.
    const timer = setTimeout(() => void load(), 0);
    return () => clearTimeout(timer);
  }, [load]);

  useCoreEvent((e) => {
    const d = e.data;
    if (d.kind === "thread_context" && d.thread_id === id) {
      const ctx: ThreadContext = d;
      contexts.set(d.thread_id, ctx);
      setContext(ctx);
      if (ctx.compacted_message_id) announce(t("a11y.chat.compacted"));
      return;
    }
    if (d.kind !== "task_updated" || d.thread_id !== id || isActive(d.status)) return;
    void load().then((messages) => {
      if (!messages) return;
      if (d.status === "done") announce(t("a11y.chat.done"));
      else if (d.status === "cancelled") announce(t("a11y.chat.stopped"));
    });
  });

  // A lost task.updated may have been this chat's end: reload, or it stays busy forever.
  useEffect(() => core.bus.onGap((topic) => topic === "task.updated" && void load()), [core.bus, load]);

  async function loadOlder() {
    if (!id || !cursor) return;
    const page = await core.api.chatHistory({ thread_id: id, cursor, limit: 50 });
    setHistory((h) => [...page.messages, ...(h ?? [])]);
    setCursor(page.next_cursor);
  }

  async function send(text: string, ref: ModelRef | null = model): Promise<boolean> {
    // One send at a time: a second Enter while chat.send is in flight is dropped.
    if (!ref || !text.trim() || sending.current) return false;
    sending.current = true;
    const m = findModel(core, ref)?.model;
    const reasoning = m?.reasoning_levels.length ? (same(ref, model) ? level : m.default_reasoning) : null;
    setSendError(undefined);
    try {
      // The agent goes with the first message only; afterwards it is fixed in the thread (C-24).
      const r = await core.api.chatSend({ thread_id: id ?? null, agent_id: id ? undefined : (agent?.id ?? null), text, model: ref, reasoning });
      setLastModel(ref);
      if (agent) setLastAgent(agent.id);
      const now = new Date().toISOString();
      const provider = core.providers?.find((p) => p.id === ref.provider_id);
      // The typed text is never kept: the user message shown is the one the core saved, with a
      // known key already [REDACTED] (ChatSent.text, else chat.history right after).
      pendingTurns.set(r.task_id, {
        threadId: r.thread_id,
        user: typeof r.text === "string" ? { id: r.message_id, role: "user", text: r.text, reasoning_text: null, turn: null, created_at: now } : undefined,
        agent: {
          id: `pending:${r.task_id}`,
          role: "agent",
          text: "",
          reasoning_text: null,
          created_at: now,
          turn: { task_id: r.task_id, model: ref, reasoning, status: "running", error: null, usage: null, billing: provider?.billing ?? "metered", est_cost_musd: null, price_version: null, duration_ms: 0 },
        },
      });
      stick.current = true;
      void core.reloadThreads();
      if (id) {
        bump();
        void load();
      } else {
        navigate({ page: "chat", id: r.thread_id }, true);
        // The view remounts for the new thread; the caret stays in the composer (§5.6.4).
        setTimeout(() => document.getElementById("composer")?.focus(), 0);
      }
      return true;
    } catch (e) {
      setSendError(asApiError(e));
      return false;
    } finally {
      sending.current = false;
    }
  }

  function stop() {
    const task = view?.find(running)?.turn?.task_id;
    if (task) void core.api.taskCancel({ task_id: task }).catch(() => {});
    document.getElementById("composer")?.focus();
  }

  function choose(ref: ModelRef) {
    const changed = !same(ref, model);
    setChosen(ref);
    setLastModel(ref);
    if (resendOnPick) {
      const text = resendOnPick;
      setResendOnPick(undefined);
      void send(text, ref);
      return;
    }
    if (changed && view?.length) {
      const text = t("chat.model.nextMessage");
      setHint(text);
      announce(text);
      setTimeout(() => setHint(undefined), 4000);
    }
  }

  // Esc stops, Ctrl+Shift+M opens the picker, Alt+↑/↓ moves between chats (design §7).
  const keys = useRef<(e: KeyboardEvent) => void>(() => {});
  useEffect(() => {
    keys.current = (e) => {
      if (e.key === "Escape" && busy && !layerOpen()) {
        e.preventDefault();
        stop();
      } else if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key.toLowerCase() === "m") {
        e.preventDefault();
        setPickerOpen(true);
      } else if (e.altKey && (e.key === "ArrowUp" || e.key === "ArrowDown")) {
        const list = core.threads ?? [];
        const at = list.findIndex((x) => x.id === id);
        const next = list[e.key === "ArrowUp" ? at - 1 : at + 1] ?? (at < 0 ? list[0] : undefined);
        if (next) {
          e.preventDefault();
          navigate({ page: "chat", id: next.id });
        }
      }
    };
  });
  useEffect(() => {
    const h = (e: KeyboardEvent) => keys.current(e);
    addEventListener("keydown", h);
    return () => removeEventListener("keydown", h);
  }, []);

  // Follow the reply while the user is within 48 px of the end; otherwise offer "Ir ao fim".
  useEffect(() => {
    const el = scrollRef.current;
    const content = contentRef.current;
    if (!el || !content || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => {
      if (stick.current) el.scrollTop = el.scrollHeight;
      else setShowJump(true);
    });
    ro.observe(content);
    return () => ro.disconnect();
  }, [history]);

  function errorActions(msg: Message) {
    return (e: ApiError): ErrorAction[] => {
      const at = view?.indexOf(msg) ?? -1;
      const userText = [...(view ?? []).slice(0, at)].reverse().find((m) => m.role === "user")?.text;
      const switchModel = { label: t("chat.error.switchModel"), run: () => (setResendOnPick(userText), setPickerOpen(true)) };
      const providerId = msg.turn?.model.provider_id;
      switch (e.code) {
        case "invalid_api_key":
        case "permission_denied":
          return [{ label: t("chat.goProviders"), run: () => navigate({ page: "providers", id: providerId }) }];
        case "model_not_found":
          return [{ label: t("chat.chooseModel"), run: switchModel.run }];
        case "context_length_exceeded":
          return [{ label: t("chat.newChat"), run: () => navigate({ page: "chat" }) }, switchModel];
        case "content_blocked":
          return [switchModel];
        case "local_unreachable":
          return [{ label: t("onboarding.local.retry"), run: () => void core.scanLocal() }, switchModel];
        case "agent_no_model":
          return [{ label: t("chat.chooseModel"), run: switchModel.run }];
        case "compaction_stalled":
          return [{ label: t("chat.newChat"), run: () => navigate({ page: "chat" }) }, switchModel];
        case "utility_model_failed":
          return [{ label: t("chat.context.chooseUtility"), run: () => navigate({ page: "settings", section: "models" }) }];
      }
      const acts: ErrorAction[] = [];
      if (e.retryable && userText) acts.push({ label: t("chat.error.retry"), run: () => void send(userText) }, switchModel);
      const local = usable.find((u) => u.provider.kind === "local");
      if (e.code === "network_unreachable" && local && userText && msg.turn?.billing !== "local") {
        const ref = { provider_id: local.provider.id, model_id: local.model.id };
        acts.push({ label: t("chat.useLocal", { model: local.model.label }), run: () => (setChosen(ref), void send(userText, ref)) });
      }
      return acts;
    };
  }

  function unavailableReason() {
    const p = found?.provider;
    if (!p) return t("chat.unavailable.removed");
    if (p.status === "detected") return t("chat.unavailable.unconfirmed");
    if (hasNoModels(p, core.models[p.id])) return t("chat.unavailable.noModels");
    if (p.kind === "local" && p.status === "error") return t("chat.unavailable.stopped");
    if (!isUsable(p)) return t("chat.unavailable.error");
    return t("chat.unavailable.gone");
  }

  // Ctrl+Shift+A (or a link) asked to focus an approval of this chat: once its card is on screen.
  useEffect(() => {
    const go = () => {
      const target = nextView.approvalId;
      if (target && focusApproval(target)) delete nextView.approvalId;
    };
    const timer = setTimeout(go, 0);
    addEventListener("oly-focus-approval", go);
    return () => {
      clearTimeout(timer);
      removeEventListener("oly-focus-approval", go);
    };
  }, [history, core.approvals]);

  // "Pedido de aprovação ↑" while a pending card of this chat is out of view (design 5.8).
  const checkPill = useCallback(() => {
    const box = scrollRef.current?.getBoundingClientRect();
    const out = pendingHere.some((a) => {
      const el = document.querySelector(`[data-approval="${CSS.escape(a.id)}"]`);
      if (!el || !box) return false;
      const r = el.getBoundingClientRect();
      return r.bottom < box.top || r.top > box.bottom;
    });
    setPillVisible(out);
  }, [pendingHere]);
  useEffect(() => {
    const timer = setTimeout(checkPill, 0);
    return () => clearTimeout(timer);
  }, [checkPill]);

  // At 75 % without a utility model nothing will summarise the chat: say so once (5.6.1).
  const percent = context?.window ? Math.round((context.used_tokens / context.window) * 100) : 0;
  useEffect(() => {
    if (percent < 75) return;
    let live = true;
    core.api.settingsGet({}).then((st) => live && setNoUtility(!st.utility_model), () => {});
    return () => {
      live = false;
    };
  }, [core.api, percent]);

  const items: ReactNode[] = [];
  let lastAgent = undefined as Message["turn"] | undefined;
  (view ?? []).forEach((m, i) => {
    if (m.role === "system") {
      items.push(
        <div key={m.id} role="separator" className="flex flex-col gap-1 text-xs text-muted">
          <span className="flex items-center gap-3">
            <span aria-hidden className="h-px flex-1 bg-border" />
            <FoldVertical aria-hidden className="size-4" />
            {t("chat.compacted")}
            <span aria-hidden className="h-px flex-1 bg-border" />
          </span>
          {m.text && (
            <details className="self-center text-sm">
              <summary className="cursor-pointer">{t("chat.compacted.show")}</summary>
              <p className="mt-1 whitespace-pre-wrap text-foreground">{m.text}</p>
            </details>
          )}
        </div>,
      );
    } else if (m.role === "user") {
      const next = view?.[i + 1]?.role === "agent" ? view[i + 1]?.turn : undefined;
      if (lastAgent && next && !same(lastAgent.model, next.model))
        items.push(<Divider key={`d-${m.id}`}>{t("chat.switch.model", { model: name(next.model) })}</Divider>);
      else if (lastAgent && next && next.reasoning && lastAgent.reasoning !== next.reasoning)
        items.push(<Divider key={`d-${m.id}`}>{t("chat.switch.reasoning", { level: levelText(t, next.reasoning) })}</Divider>);
      items.push(<UserMessage key={m.id} message={m} />);
    } else {
      items.push(<AgentMessage key={m.turn?.task_id ?? m.id} message={m} agent={agent} announce={announce} errorActions={errorActions(m)} />);
      if (m.turn) lastAgent = m.turn;
    }
  });

  const onlyLocal = usable.length > 0 && usable.every((u) => u.provider.kind === "local") && !core.providers?.some((p) => p.kind === "api");
  const localProvider = usable[0]?.provider;
  const localCount = usable.filter((u) => u.provider.id === localProvider?.id).length;

  return (
    <>
      <ContentHeader>
        <AgentChip
          agent={agent}
          agents={agents ?? []}
          fixed={!!id}
          open={agentPickerOpen}
          onOpenChange={setAgentPickerOpen}
          onChange={(next) => {
            setChosenAgent(next);
            setChosen(null); // the composer takes the new agent's default model
            setLastAgent(next);
          }}
        />
        <h1 className="min-w-0 truncate font-semibold">{title}</h1>
        {project && (
          <span className="flex min-w-0 items-center gap-1 text-sm text-muted">
            <span className="truncate">{project.name}</span>
            {workspace?.branch && (
              <>
                <GitBranch aria-hidden className="size-3.5 shrink-0" />
                <span className="truncate">{workspace.branch}</span>
              </>
            )}
          </span>
        )}
        <span className="flex-1" />
        {percent >= 60 && (
          <Hint text={t("chat.context.meterHint")}>
            <span tabIndex={0} className="tabular shrink-0 text-sm text-muted">
              {t("chat.context.meter", { percent: `${percent}%` })}
              <span className="sr-only">. {t("chat.context.meterHint")}</span>
            </span>
          </Hint>
        )}
        {workspace && (
          <>
            {workspace.pr_url && <ExternalLink href={workspace.pr_url}>{t("finish.pr", { number: workspace.pr_number ?? "" })}</ExternalLink>}
            {workspace.worktree && (
              <Button size="sm" onClick={onFinish} disabled={busy}>
                <GitPullRequest aria-hidden />
                {t(workspace.pr_number === null ? "finish.button" : "finish.again")}
              </Button>
            )}
            <IconButton label={t(changesOpen ? "changes.hide" : "changes.show")} aria-pressed={changesOpen} onClick={() => onChangesOpen(!changesOpen)}>
              <FileDiff aria-hidden />
            </IconButton>
          </>
        )}
      </ContentHeader>
      <div ref={statusRef} role="status" data-testid="chat-status" className="sr-only" />
      <main id="main" tabIndex={-1} data-region className="relative flex min-h-0 flex-1 flex-col">
        <div
          ref={scrollRef}
          data-testid="chat-scroll"
          className="flex-1 overflow-y-auto"
          onScroll={(e) => {
            const el = e.currentTarget;
            stick.current = el.scrollHeight - el.scrollTop - el.clientHeight <= 48;
            if (stick.current) setShowJump(false);
            if (pendingHere.length) checkPill();
          }}
        >
          <div ref={contentRef} className="mx-auto flex max-w-content flex-col gap-6 px-4 py-6">
            {cursor && (
              <Button size="sm" variant="ghost" className="self-center" onClick={() => void loadOlder()}>
                {t("chat.msg.older")}
              </Button>
            )}
            {loadError ? (
              <div className="flex flex-col items-start gap-2">
                <p>{t("chat.loadError")}</p>
                <Button size="sm" onClick={() => void load()}>
                  {t("common.retry")}
                </Button>
              </div>
            ) : !view ? (
              <div className="flex flex-col gap-4">
                <Skeleton className="h-12 w-2/3" />
                <Skeleton className="h-24 w-full" />
                <Skeleton className="h-12 w-1/2" />
              </div>
            ) : view.length === 0 ? (
              <div className="flex flex-col items-center gap-1 py-16 text-center">
                {agent && <AgentAvatar agent={agent} size={64} className="mb-2" />}
                <h2 className="text-xl font-semibold">{agent ? agent.name : (workspace?.branch ?? project?.name ?? t("chat.empty.title"))}</h2>
                {agent?.role && <p className="text-muted">{agent.role}</p>}
                {agent?.description && <p className="max-w-md text-muted">{agent.description}</p>}
                {agent && <p className="mt-2">{t("chat.empty.agent", { agent: agent.name })}</p>}
                {model && <p className="text-sm text-muted">{t("chat.empty.body", { model: name(model) })}</p>}
              </div>
            ) : (
              items
            )}
          </div>
        </div>
        {pillVisible && pendingHere[0] && (
          <Button
            size="sm"
            variant="primary"
            className="anim-fade absolute bottom-56 left-1/2 -translate-x-1/2 shadow-overlay"
            onClick={() => pendingHere[0] && focusApproval(pendingHere[0].id)}
          >
            <ArrowUp aria-hidden />
            {t("approval.jump")}
          </Button>
        )}
        {showJump && (
          <Button
            size="sm"
            className="anim-pop absolute bottom-44 left-1/2 -translate-x-1/2 shadow-overlay"
            onClick={() => {
              const el = scrollRef.current;
              stick.current = true;
              setShowJump(false);
              el?.scrollTo({ top: el.scrollHeight, behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" });
            }}
          >
            <ArrowDown aria-hidden />
            {t("chat.jumpToEnd")}
          </Button>
        )}
        <div className="mx-auto flex w-full max-w-content flex-col gap-2 px-4 pb-2">
          {notice && (
            <Banner tone="success" onDismiss={onNotice}>
              {notice}
            </Banner>
          )}
          {!id && onlyLocal && localProvider && !prefs.dismissedLocalFound && (
            <Banner
              tone="info"
              live={false}
              onDismiss={() => setPrefs({ dismissedLocalFound: true })}
              actions={
                <Button size="sm" onClick={() => shell.openAddProvider()}>
                  {t("onboarding.localFound.addKey")}
                </Button>
              }
            >
              {t("onboarding.localFound", { vendor: vendorName(localProvider.vendor, t), count: localCount })}
            </Banner>
          )}
          {usable.length === 0 ? (
            <Banner tone="warning" live={false} actions={<Button size="sm" onClick={() => navigate({ page: "providers" })}>{t("chat.goProviders")}</Button>}>
              {t("chat.noModels")}
            </Banner>
          ) : (
            model &&
            !available && (
              <Banner tone="warning" live={false} actions={<Button size="sm" onClick={() => setPickerOpen(true)}>{t("chat.chooseModel")}</Button>}>
                {t("chat.modelUnavailable", { model: name(model), reason: unavailableReason() })}
              </Banner>
            )
          )}
          {percent >= 75 && noUtility && (
            <Banner tone="info" live={false} actions={<Button size="sm" onClick={() => navigate({ page: "settings", section: "models" })}>{t("chat.context.chooseUtility")}</Button>}>
              {t("chat.context.noUtility")}
            </Banner>
          )}
          {sendError && <Banner tone="danger">{errorText(t, sendError, { vendor: found?.provider ? vendorName(found.provider.vendor, t) : "", agent: agent?.name ?? "" })}</Banner>}
        </div>
        {id && agent?.archived_at ? (
          <div className="mx-auto mb-4 flex w-full max-w-content flex-wrap items-center gap-3 rounded-md border border-border bg-sunken px-4 py-3">
            <p className="min-w-0 flex-1">{t("chat.archived", { name: agent.name })}</p>
            <Button size="sm" onClick={() => void core.api.agentUnarchive({ agent_id: agent.id }).then(() => core.reloadAgents(), () => {})}>
              {t("common.unarchive")}
            </Button>
          </div>
        ) : (
        <Composer
          key={id ?? "new"}
          draftKey={id ?? "new"}
          disabled={!available}
          loading={!view}
          busy={busy}
          hint={hint}
          onSend={(text) => send(text)}
          onStop={stop}
        >
          <ModelPicker value={model} agentDefault={agent?.model} onChange={choose} open={pickerOpen} onOpenChange={(o) => (setPickerOpen(o), !o && setResendOnPick(undefined))} />
          <ReasoningPicker levels={levels} value={level} onChange={setChosenLevel} />
        </Composer>
        )}
      </main>
    </>
  );
}

function Divider({ children }: { children: ReactNode }) {
  return (
    <div role="separator" className="flex items-center gap-3 text-xs text-muted">
      <span aria-hidden className="h-px flex-1 bg-border" />
      {children}
      <span aria-hidden className="h-px flex-1 bg-border" />
    </div>
  );
}
