import "../../i18n/studio";
import { useCallback, useEffect, useRef, useState } from "react";
import * as Menu from "@radix-ui/react-dropdown-menu";
import * as Pop from "@radix-ui/react-popover";
import { Ellipsis, Plus } from "lucide-react";
import type { Agent, McpLogLine, McpServer, McpToolList } from "../../api/bindings";
import { asApiError, sortAgents, useCore, useCoreEvent } from "../../core/core";
import { errorText, useT } from "../../i18n";
import { fmtDate, fmtTime } from "../../lib/format";
import { arrowNav } from "../../lib/keys";
import { usePrefs } from "../../lib/prefs";
import { navigate, routePath } from "../../lib/router";
import { cn } from "../../lib/utils";
import { ContentHeader, ListLayout, ListToggle } from "../../app/layout";
import { useTitle } from "../../app/shell-context";
import { Button } from "../../components/ui/button";
import { ConfirmDialog } from "../../components/ui/dialog";
import { Badge, Banner, IconButton, menuItemClass, popoverClass, Skeleton, StatusLabel, useAnnouncer } from "../../components/ui/misc";
import { AgentAvatar } from "../../components/agent-avatar";
import { McpServerDialog } from "./McpServerDialog";
import { mcpNext } from "./session";
import { mcpStatus } from "./status";

const LOG_MAX = 1000;
const ERROR_STATES = ["failed", "unreachable", "auth_failed"];

/** Design 5.11 (EST-05): register once, see whether it is alive, understand the error without a terminal. */
export function McpPage({ id }: { id?: string }) {
  const t = useT();
  const core = useCore();
  const [servers, setServers] = useState<McpServer[]>();
  const [error, setError] = useState<ReturnType<typeof asApiError>>();
  const [dialog, setDialog] = useState<{ server?: McpServer } | undefined>(() => (mcpNext.add ? {} : undefined));
  const [statusRef, announce] = useAnnouncer();
  const selected = servers?.find((s) => s.id === id);
  useTitle(selected?.name ?? t("mcp.title"));

  const load = useCallback(async () => {
    try {
      setServers((await core.api.mcpList({})).servers);
      setError(undefined);
    } catch (e) {
      setError(asApiError(e));
    }
  }, [core.api]);

  useEffect(() => {
    delete mcpNext.add;
    const timer = setTimeout(() => void load(), 0);
    return () => clearTimeout(timer);
  }, [load]);

  useCoreEvent((e) => {
    const d = e.data;
    if (d.kind === "mcp_status") setServers((list) => list?.map((s) => (s.id === d.server_id ? { ...s, state: d.state, attempt: d.attempt, last_error: d.last_error } : s)));
    if (d.kind === "mcp_status" && (d.state === "running" || d.state === "reachable" || d.state === "stopped")) void load();
  });

  useEffect(() => {
    if (!id && servers?.[0] && matchMedia("(min-width: 1100px)").matches) navigate({ page: "mcp", id: servers[0].id }, true);
  }, [id, servers]);

  const tabbable = selected?.id ?? servers?.[0]?.id;
  const list = (
    <nav aria-label={t("mcp.title")} data-region className="flex min-h-0 flex-1 flex-col">
      <div className="flex h-12 shrink-0 items-center justify-between border-b border-border px-4">
        <h2 className="font-semibold">{t("mcp.title")}</h2>
        <IconButton label={t("mcp.list.add")} onClick={() => setDialog({})} data-close-list>
          <Plus aria-hidden />
        </IconButton>
      </div>
      <div className="flex-1 overflow-y-auto p-2" onKeyDown={arrowNav}>
        {!servers && !error && (
          <div className="flex flex-col gap-3 p-2">
            {Array.from({ length: 3 }, (_, i) => (
              <Skeleton key={i} className="h-5" />
            ))}
          </div>
        )}
        <ul>
          {servers?.map((s) => {
            const st = mcpStatus(t, s);
            return (
              <li key={s.id}>
                <a
                  data-item
                  href={`#${routePath({ page: "mcp", id: s.id })}`}
                  aria-current={s.id === id ? "page" : undefined}
                  tabIndex={s.id === tabbable ? 0 : -1}
                  className={cn("flex items-center gap-2 rounded-md px-2 py-1.5 hover:bg-background", s.id === id && "bg-accent-soft hover:bg-accent-soft")}
                >
                  <span className="flex-1 truncate font-mono">{s.name}</span>
                  <Badge>{t(s.transport === "stdio" ? "mcp.transport.stdio" : "mcp.transport.http")}</Badge>
                  <StatusLabel status={st.status} text={st.text} hideText />
                </a>
              </li>
            );
          })}
        </ul>
      </div>
    </nav>
  );

  return (
    <ListLayout list={list} listTitle={t("mcp.title")}>
      <ContentHeader>
        <ListToggle label={t("nav.showMcp")} />
      </ContentHeader>
      <main id="main" tabIndex={-1} data-region className="flex-1 overflow-y-auto p-6">
        <div className="mx-auto flex max-w-content flex-col gap-4">
          {error && (
            <Banner tone="danger" actions={<Button size="sm" onClick={() => void load()}>{t("common.retry")}</Button>}>
              {errorText(t, error)}
            </Banner>
          )}
          {selected ? (
            <ServerDetail key={selected.id} server={selected} reload={load} onEdit={() => setDialog({ server: selected })} announce={announce} />
          ) : servers && !servers.length ? (
            <div className="flex flex-col items-start gap-3">
              <p className="text-muted">{t("mcp.empty")}</p>
              <Button variant="primary" onClick={() => setDialog({})}>
                {t("mcp.list.add")}
              </Button>
            </div>
          ) : (
            servers && <p className="text-muted">{t("mcp.select")}</p>
          )}
        </div>
      </main>
      {dialog && (
        <McpServerDialog
          server={dialog.server}
          onClose={() => setDialog(undefined)}
          onSaved={(s) => {
            setDialog(undefined);
            void load();
            const back = mcpNext.back;
            delete mcpNext.back;
            navigate(back ? { page: "agents", id: back, tab: "mcp" } : { page: "mcp", id: s.id });
          }}
        />
      )}
      <div ref={statusRef} role="status" className="sr-only" />
    </ListLayout>
  );
}

function ServerDetail({ server: s, reload, onEdit, announce }: { server: McpServer; reload: () => Promise<void>; onEdit: () => void; announce: (s: string) => void }) {
  const t = useT();
  const { lang } = usePrefs();
  const core = useCore();
  const [tools, setTools] = useState<McpToolList>();
  const [lines, setLines] = useState<McpLogLine[]>([]);
  const [busy, setBusy] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [error, setError] = useState<ReturnType<typeof asApiError>>();
  const logRef = useRef<HTMLDivElement>(null);
  const st = mcpStatus(t, s);
  const users = sortAgents((core.agents ?? []).filter((a) => s.agent_ids.includes(a.id)), lang);
  const failed = ERROR_STATES.includes(s.state);
  const lastLine = [...lines].reverse().find((l) => l.stream === "stderr")?.text;

  useEffect(() => {
    core.api.mcpTools({ server_id: s.id }).then(setTools, () => {});
  }, [core.api, s.id, s.state]);

  useEffect(() => {
    core.api.mcpLogs({ server_id: s.id, before_seq: null, limit: LOG_MAX }).then((p) => setLines(p.lines), () => {});
  }, [core.api, s.id]);

  // New lines in batches (`mcp.log:<id>`, C-20); the ring keeps the last 1,000.
  useCoreEvent((e) => {
    if (e.data.kind !== "mcp_log" || e.data.server_id !== s.id) return;
    const batch = e.data.lines;
    setLines((l) => [...l, ...batch.filter((x) => !l.some((y) => y.seq === x.seq))].slice(-LOG_MAX));
  });

  async function act(run: () => Promise<unknown>) {
    setBusy(true);
    setError(undefined);
    try {
      await run();
      await reload();
    } catch (e) {
      const ae = asApiError(e);
      if (ae.code !== "confirmation_cancelled") setError(ae);
    } finally {
      setBusy(false);
    }
  }

  const start = () => act(() => core.api.mcpStart({ server_id: s.id }));
  const stop = () => act(() => core.api.mcpStop({ server_id: s.id }));
  const host = s.url && URL.canParse(s.url) ? new URL(s.url).host : (s.url ?? "");
  const showLog = () => logRef.current?.focus();

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-2">
        <div className="flex flex-wrap items-center gap-3">
          <h1 className="font-mono text-xl font-semibold">{s.name}</h1>
          <StatusLabel status={st.status} text={st.text} />
          {s.state === "running" && s.memory_mb !== null && <span className="text-sm text-muted">{t("mcp.memory", { mb: s.memory_mb })}</span>}
        </div>
        <p className="break-all text-sm text-muted">
          {t(s.transport === "stdio" ? "mcp.transport.stdio" : "mcp.transport.http")} · <span className="font-mono">{s.transport === "stdio" ? [s.command, ...s.args].join(" ") : s.url}</span>
        </p>
        {(s.env.length > 0 || s.headers.length > 0) && (
          <p className="text-sm text-muted">
            {t(s.transport === "stdio" ? "mcp.config.env" : "mcp.config.headers")}:{" "}
            {(s.transport === "stdio" ? s.env : s.headers).map((x) => (
              <span key={x.name} className="mr-2 font-mono">
                {x.name}={t("mcp.config.secret", { hint: x.fingerprint })}
              </span>
            ))}
          </p>
        )}
        <div className="flex flex-wrap gap-2">
          {s.transport === "http" ? (
            <Button loading={busy} onClick={() => void start()}>
              {t("mcp.action.test")}
            </Button>
          ) : s.state === "running" || s.state === "restarting" ? (
            <>
              <Button loading={busy} onClick={() => void stop()}>
                {t("mcp.action.stop")}
              </Button>
              <Button disabled={busy} onClick={() => void start()}>
                {t("mcp.action.restart")}
              </Button>
            </>
          ) : failed ? (
            <>
              <Button variant="primary" loading={busy} onClick={() => void start()}>
                {t("mcp.action.startAgain")}
              </Button>
              <Button onClick={showLog}>{t("mcp.action.viewLog")}</Button>
            </>
          ) : (
            <Button variant="primary" loading={busy || s.state === "starting"} onClick={() => void start()}>
              {t("mcp.action.start")}
            </Button>
          )}
          <Button onClick={onEdit}>{t("mcp.action.edit")}</Button>
          <Menu.Root>
            <Menu.Trigger asChild>
              <IconButton label={`${t("common.more")}: ${s.name}`}>
                <Ellipsis aria-hidden />
              </IconButton>
            </Menu.Trigger>
            <Menu.Portal>
              <Menu.Content align="end" className={popoverClass}>
                <Menu.Item className={cn(menuItemClass, "text-destructive")} onSelect={() => setRemoving(true)}>
                  {t("mcp.action.remove")}
                </Menu.Item>
              </Menu.Content>
            </Menu.Portal>
          </Menu.Root>
        </div>
      </div>

      {failed && s.last_error && (
        <Banner tone="danger" live={false}>
          {errorText(t, s.last_error, { host, server: s.name, command: s.command ?? "" })}
          {lastLine && (
            <span className="mt-1 block">
              {t("mcp.error.lastLine")} <code className="break-all font-mono text-sm">{lastLine}</code>
            </span>
          )}
        </Banner>
      )}
      {error && <Banner tone="danger">{errorText(t, error, { host, server: s.name })}</Banner>}
      {s.warnings.includes("unpinned_package") && <Banner tone="warning" live={false}>{t("mcp.warning.unpinned_package")}</Banner>}

      <section className="flex flex-col gap-2">
        <h2 className="text-lg font-semibold">{t("mcp.agents.title")}</h2>
        <div className="flex flex-wrap items-center gap-3">
          {users.length ? (
            users.map((a) => (
              <a key={a.id} href={`#${routePath({ page: "agents", id: a.id, tab: "mcp" })}`} className="inline-flex items-center gap-1.5 text-primary underline-offset-2 hover:underline">
                <AgentAvatar agent={a} size={20} />
                {a.name}
              </a>
            ))
          ) : (
            <p className="text-muted">{t("mcp.agents.none")}</p>
          )}
          <ManageAgents server={s} onChanged={reload} announce={announce} />
        </div>
      </section>

      <section className="flex flex-col gap-2">
        <h2 className="text-lg font-semibold">
          {t("mcp.tools.title", { count: tools?.tools.length ?? s.tools_count ?? 0 })}
          {tools?.listed_at && s.state !== "running" && s.state !== "reachable" && <span className="ml-2 text-sm font-normal text-muted">{t("mcp.tools.listedAt", { time: fmtDate(tools.listed_at, lang, { dateStyle: "short", timeStyle: "short" }) })}</span>}
        </h2>
        {!tools ? (
          <Skeleton className="h-16" />
        ) : !tools.tools.length ? (
          <p className="text-muted">{s.state === "stopped" || s.state === "unknown" ? t("mcp.tools.stopped") : t("mcp.tools.none")}</p>
        ) : (
          <table className="w-full border-collapse text-sm">
            <thead>
              <tr className="text-left text-xs text-muted">
                <th scope="col" className="py-1 pr-3 font-medium">{t("mcp.tools.col.name")}</th>
                <th scope="col" className="py-1 font-medium">{t("mcp.tools.col.description")}</th>
              </tr>
            </thead>
            <tbody>
              {tools.tools.map((tl) => (
                <tr key={tl.name} className="border-t border-border align-top">
                  <th scope="row" className="py-1.5 pr-3 text-left font-mono font-normal">
                    {tl.name}
                  </th>
                  {/* Untrusted text from the server (RNF-SEG-04): plain text, whole, never Markdown. */}
                  <td className="py-1.5">
                    <span className="whitespace-pre-wrap [overflow-wrap:anywhere]">{tl.description}</span>
                    {(tl.writes || tl.destructive) && <Badge className="ml-2 whitespace-nowrap">⚠ {t("mcp.tools.writes")}</Badge>}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>

      <LogView name={s.name} lines={lines} logRef={logRef} announce={announce} />

      <ConfirmDialog
        open={removing}
        onOpenChange={setRemoving}
        busy={busy}
        title={t("mcp.remove.title", { name: s.name })}
        body={users.length ? t("mcp.remove.body", { count: users.length, agents: users.map((a) => a.name).join(", ") }) : t("mcp.remove.bodyNone")}
        confirm={t("mcp.remove.confirm")}
        onConfirm={() =>
          void act(async () => {
            await core.api.mcpRemove({ server_id: s.id });
            setRemoving(false);
            announce(t("a11y.mcp.removed", { name: s.name }));
            navigate({ page: "mcp" }, true);
          })
        }
      />
    </div>
  );
}

/** "Gerenciar": one switch per agent, the same as the agent's MCP tab (5.11). Turning on is widening. */
function ManageAgents({ server, onChanged, announce }: { server: McpServer; onChanged: () => Promise<void>; announce: (s: string) => void }) {
  const t = useT();
  const { lang } = usePrefs();
  const core = useCore();
  const [error, setError] = useState<ReturnType<typeof asApiError>>();
  const agents = sortAgents((core.agents ?? []).filter((a) => !a.archived_at), lang);

  async function toggle(a: Agent, on: boolean) {
    setError(undefined);
    try {
      const cur = await core.api.agentMcpGet({ agent_id: a.id });
      const tools = await core.api.mcpTools({ server_id: server.id }).catch(() => undefined);
      const rest = cur.servers
        .filter((x) => x.server_id !== server.id)
        .map((x) => ({ server_id: x.server_id, tools: x.tools?.map((tl) => ({ name: tl.name, allowed: tl.allowed, read_only: tl.read_only, sha256: tl.sha256 })) ?? null }));
      const add = { server_id: server.id, tools: tools?.tools.length ? tools.tools.map((tl) => ({ name: tl.name, allowed: true, read_only: false, sha256: tl.sha256 })) : null };
      await core.api.agentMcpSet({ agent_id: a.id, servers: on ? [...rest, add] : rest });
      announce(t("perms.saved"));
      await onChanged();
    } catch (e) {
      const ae = asApiError(e);
      if (ae.code === "confirmation_cancelled") announce(t("perms.cancelled"));
      else setError(ae);
    }
  }

  return (
    <Pop.Root>
      <Pop.Trigger asChild>
        <Button size="sm" variant="ghost">
          {t("mcp.agents.manage")}
        </Button>
      </Pop.Trigger>
      <Pop.Portal>
        <Pop.Content sideOffset={4} align="start" className={cn(popoverClass, "flex w-72 flex-col gap-1 p-3")}>
          {error && <p className="text-sm text-destructive">{errorText(t, error)}</p>}
          {agents.map((a) => (
            <label key={a.id} className="flex items-center gap-2 py-1">
              <input type="checkbox" role="switch" checked={server.agent_ids.includes(a.id)} onChange={(e) => void toggle(a, e.target.checked)} className="size-4 accent-primary" />
              <AgentAvatar agent={a} size={20} />
              {a.name}
            </label>
          ))}
        </Pop.Content>
      </Pop.Portal>
    </Pop.Root>
  );
}

/**
 * Design 5.11 `LogView`: scrolls inside itself, pinned to the end until the user scrolls up (as the
 * chat). `role="log"` with `aria-live="off"`: nothing is read by itself. "Pausar" freezes the view
 * (collection goes on), "Limpar" clears only the view.
 */
function LogView({ name, lines, logRef, announce }: { name: string; lines: McpLogLine[]; logRef: React.RefObject<HTMLDivElement | null>; announce: (s: string) => void }) {
  const t = useT();
  const { lang } = usePrefs();
  const [onlyErrors, setOnlyErrors] = useState(false);
  const [frozen, setFrozen] = useState<McpLogLine[]>();
  const [clearedAt, setClearedAt] = useState(0);
  const stick = useRef(true);
  const visible = (frozen ?? lines).filter((l) => l.seq > clearedAt && (!onlyErrors || l.stream === "stderr"));

  useEffect(() => {
    const el = logRef.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [visible.length, logRef]);

  return (
    <section className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="mr-auto text-lg font-semibold">{t("mcp.log.title")}</h2>
        <label className="flex items-center gap-1 text-sm">
          <input type="checkbox" checked={onlyErrors} onChange={(e) => setOnlyErrors(e.target.checked)} className="size-4 accent-primary" />
          {t("mcp.log.onlyErrors")}
        </label>
        <Button size="sm" variant="ghost" aria-pressed={!!frozen} onClick={() => setFrozen((f) => (f ? undefined : lines))}>
          {t(frozen ? "mcp.log.resume" : "mcp.log.pause")}
        </Button>
        <Button
          size="sm"
          variant="ghost"
          onClick={() => {
            void navigator.clipboard?.writeText(visible.map((l) => `${fmtTime(l.at, lang)} ${l.stream === "stderr" ? "stderr: " : ""}${l.text}`).join("\n"));
            announce(t("mcp.log.copied"));
          }}
        >
          {t("mcp.log.copy")}
        </Button>
        <Button size="sm" variant="ghost" onClick={() => setClearedAt(lines.at(-1)?.seq ?? 0)}>
          {t("mcp.log.clear")}
        </Button>
      </div>
      <div
        ref={logRef}
        role="log"
        aria-live="off"
        aria-label={t("mcp.log.label", { name })}
        tabIndex={0}
        onScroll={(e) => {
          const el = e.currentTarget;
          stick.current = el.scrollHeight - el.scrollTop - el.clientHeight <= 24;
        }}
        className="h-80 overflow-y-auto rounded-md bg-sunken p-2 font-mono text-xs"
      >
        {visible.length === 0 ? (
          <p className="text-muted">{t("mcp.log.empty")}</p>
        ) : (
          visible.map((l) => (
            <div key={l.seq} className={cn("whitespace-pre-wrap [overflow-wrap:anywhere]", l.stream === "app" && "text-muted")}>
              <span className="tabular">{fmtTime(l.at, lang)}</span> {l.stream === "stderr" ? "stderr: " : ""}
              {l.text}
            </div>
          ))
        )}
      </div>
    </section>
  );
}
