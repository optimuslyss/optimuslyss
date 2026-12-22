import { useCallback, useEffect, useState } from "react";
import type { Agent, AgentMcp, AgentMcpServerInput, AgentMcpToolInput, McpServer, McpToolList } from "../../api/bindings";
import { asApiError, useCore, useCoreEvent } from "../../core/core";
import { errorText, useT } from "../../i18n";
import { navigate } from "../../lib/router";
import { Button } from "../../components/ui/button";
import { Badge, Banner, Skeleton, StatusLabel } from "../../components/ui/misc";
import { mcpStatus } from "../mcp/status";
import { mcpNext } from "../mcp/session";

/**
 * Design 5.11.2 with the plan's change (A-16): per tool, "liberar" and the user's own "só lê"
 * mark (the only one that spares a call from approval in a tainted turn); the server's own
 * annotation is only a hint. Turning a server or a tool on is widening: native dialog.
 */
export function AgentMcpTab({ agent, announce }: { agent: Agent; announce: (s: string) => void }) {
  const t = useT();
  const core = useCore();
  const [servers, setServers] = useState<McpServer[]>();
  const [mine, setMine] = useState<AgentMcp>();
  const [tools, setTools] = useState<Record<string, McpToolList>>({});
  const [error, setError] = useState<ReturnType<typeof asApiError>>();
  const [confirming, setConfirming] = useState(false);
  const readOnly = !!agent.archived_at;

  const load = useCallback(async () => {
    try {
      const [list, own] = await Promise.all([core.api.mcpList({}), core.api.agentMcpGet({ agent_id: agent.id })]);
      setServers(list.servers);
      setMine(own);
      const lists = await Promise.all(list.servers.map((s) => core.api.mcpTools({ server_id: s.id }).catch(() => undefined)));
      setTools(Object.fromEntries(lists.filter((x): x is McpToolList => !!x).map((x) => [x.server_id, x])));
    } catch (e) {
      setError(asApiError(e));
    }
  }, [core.api, agent.id]);

  useEffect(() => {
    const timer = setTimeout(() => void load(), 0);
    return () => clearTimeout(timer);
  }, [load]);

  useCoreEvent((e) => {
    if (e.data.kind === "mcp_status") void load();
  });

  async function save(next: AgentMcpServerInput[]) {
    setError(undefined);
    setConfirming(true);
    try {
      setMine(await core.api.agentMcpSet({ agent_id: agent.id, servers: next }));
      announce(t("perms.saved"));
    } catch (e) {
      const ae = asApiError(e);
      if (ae.code === "confirmation_cancelled") announce(t("perms.cancelled"));
      else setError(ae);
    } finally {
      setConfirming(false);
    }
  }

  if (!servers || !mine)
    return error ? (
      <Banner tone="danger" actions={<Button size="sm" onClick={() => void load()}>{t("common.retry")}</Button>}>
        {errorText(t, error)}
      </Banner>
    ) : (
      <div aria-hidden className="flex flex-col gap-2">
        <Skeleton className="h-12" />
        <Skeleton className="h-12" />
      </div>
    );

  if (!servers.length)
    return (
      <div className="flex flex-col items-start gap-2">
        <p className="text-muted">{t("mcp.agent.empty")}</p>
        {!readOnly && (
          <Button
            onClick={() => {
              mcpNext.add = true;
              mcpNext.back = agent.id;
              navigate({ page: "mcp" });
            }}
          >
            {t("mcp.list.add")}
          </Button>
        )}
      </div>
    );

  /**
   * The whole tab as `agent.mcp_set` takes it, each tool with its pinned hash: saving another
   * choice never accepts a definition that changed (A-16).
   */
  const inputs = (): AgentMcpServerInput[] =>
    mine.servers.map((s) => ({ server_id: s.server_id, tools: s.tools ? s.tools.map((tl) => ({ name: tl.name, allowed: tl.allowed, read_only: tl.read_only, sha256: tl.sha256 })) : null }));

  const toggle = (server: McpServer, on: boolean) => {
    const listed = tools[server.id]?.tools ?? [];
    const rest = inputs().filter((x) => x.server_id !== server.id);
    void save(on ? [...rest, { server_id: server.id, tools: listed.length ? listed.map((tl) => ({ name: tl.name, allowed: true, read_only: false, sha256: tl.sha256 })) : null }] : rest);
  };

  const mapTools = (serverId: string, f: (tl: AgentMcpToolInput) => AgentMcpToolInput) =>
    void save(inputs().map((s) => (s.server_id !== serverId ? s : { ...s, tools: s.tools && s.tools.map(f) })));

  /** Allowing a tool pins the definition on the screen: the listed one. */
  const setTool = (serverId: string, name: string, patch: { allowed?: boolean; read_only?: boolean }) => {
    const sha256 = patch.allowed ? tools[serverId]?.tools.find((x) => x.name === name)?.sha256 : undefined;
    mapTools(serverId, (tl) => (tl.name === name ? { ...tl, ...patch, ...(sha256 && { sha256 }) } : tl));
  };

  /** "All" leaves out what changed: each of those is allowed on its own, after reading the change. */
  const setAll = (serverId: string, allowed: boolean) => {
    const changed = new Set(mine.servers.find((s) => s.server_id === serverId)?.tools?.filter((tl) => tl.changed).map((tl) => tl.name));
    mapTools(serverId, (tl) => (allowed && changed.has(tl.name) ? tl : { ...tl, allowed }));
  };

  return (
    <div inert={confirming || undefined} className="flex flex-col gap-4">
      {confirming && (
        <p role="status" className="rounded-md bg-accent-soft px-3 py-2 text-sm">
          {t("perms.confirming")}
        </p>
      )}
      {error && <Banner tone="danger">{errorText(t, error)}</Banner>}
      <ul className="flex flex-col gap-3">
        {servers.map((s) => {
          const use = mine.servers.find((x) => x.server_id === s.id);
          const status = mcpStatus(t, s);
          const listed = tools[s.id]?.tools ?? [];
          const own = use?.tools;
          const allowed = own?.filter((x) => x.allowed && !x.changed).length ?? listed.length;
          return (
            <li key={s.id} className="flex flex-col gap-2 rounded-md border border-border p-3">
              <div className="flex flex-wrap items-center gap-3">
                <label className="flex items-center gap-2 font-medium">
                  <input type="checkbox" role="switch" checked={!!use} disabled={readOnly} aria-label={t("mcp.agent.useLabel", { server: s.name })} onChange={(e) => toggle(s, e.target.checked)} className="size-4 accent-primary" />
                  <span className="font-mono">{s.name}</span>
                </label>
                <Badge>{t(s.transport === "stdio" ? "mcp.transport.stdio" : "mcp.transport.http")}</Badge>
                <StatusLabel status={status.status} text={status.text} />
              </div>
              {use && s.transport === "http" && <p className="text-sm text-muted">{t("mcp.agent.remoteTaint")}</p>}
              {use &&
                (own === null || own === undefined ? (
                  <div className="flex flex-wrap items-center gap-2 text-sm">
                    <p className="text-muted">{t("mcp.agent.toolsUnknown")}</p>
                    {!readOnly && s.transport === "stdio" && (
                      <Button size="sm" onClick={() => void core.api.mcpStart({ server_id: s.id }).then(load, (e) => setError(asApiError(e)))}>
                        {t("mcp.action.start")}
                      </Button>
                    )}
                  </div>
                ) : (
                  <details>
                    <summary className="cursor-pointer text-sm">{t("mcp.agent.tools", { allowed, total: own.length })}</summary>
                    <div className="mt-2 flex flex-col gap-2">
                      <p className="text-xs text-muted">{t("mcp.agent.readOnlyHint")}</p>
                      {!readOnly && (
                        <div className="flex gap-2">
                          <Button size="sm" variant="ghost" onClick={() => setAll(s.id, true)}>
                            {t("mcp.agent.allowAll")}
                          </Button>
                          <Button size="sm" variant="ghost" onClick={() => setAll(s.id, false)}>
                            {t("mcp.agent.denyAll")}
                          </Button>
                        </div>
                      )}
                      <ul className="flex flex-col gap-1">
                        {own.map((tl) => {
                          const def = listed.find((x) => x.name === tl.name);
                          return (
                            <li key={tl.name} className="flex flex-wrap items-center gap-x-4 gap-y-1 text-sm">
                              <label className="flex min-w-48 items-center gap-2">
                                <input type="checkbox" checked={tl.allowed && !tl.changed} disabled={readOnly} aria-label={t("mcp.agent.allowTool", { tool: tl.name })} onChange={(e) => setTool(s.id, tl.name, { allowed: e.target.checked })} className="size-4 accent-primary" />
                                <span className="font-mono">{tl.name}</span>
                              </label>
                              <label className="flex items-center gap-1 text-muted">
                                <input type="checkbox" checked={tl.read_only} disabled={readOnly || !tl.allowed} aria-label={t("mcp.agent.readOnlyLabel", { tool: tl.name })} onChange={(e) => setTool(s.id, tl.name, { read_only: e.target.checked })} className="size-4 accent-primary" />
                                <span aria-hidden>{t("mcp.agent.readOnly")}</span>
                              </label>
                              {def?.writes && <span className="text-xs text-muted">⚠ {t("mcp.agent.writesHint")}</span>}
                              {tl.changed && <span className="text-xs text-warning">{t("mcp.agent.changed")}</span>}
                              {/* Untrusted text from the server: whole and plain, since it is what the user allows (A-16). */}
                              {tl.change ? (
                                <pre tabIndex={0} role="group" aria-label={t("mcp.agent.change", { tool: tl.name })} className="max-h-60 w-full overflow-auto whitespace-pre-wrap rounded-sm bg-sunken px-2 py-1 font-mono text-xs [overflow-wrap:anywhere]">
                                  {tl.change}
                                </pre>
                              ) : (
                                def?.description && (
                                  <p role="note" aria-label={t("mcp.agent.description", { tool: tl.name })} className="w-full whitespace-pre-wrap text-xs text-muted [overflow-wrap:anywhere]">
                                    {def.description}
                                  </p>
                                )
                              )}
                            </li>
                          );
                        })}
                      </ul>
                    </div>
                  </details>
                ))}
            </li>
          );
        })}
      </ul>
    </div>
  );
}
