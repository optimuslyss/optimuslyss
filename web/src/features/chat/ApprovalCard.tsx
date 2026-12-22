import { useId, useState } from "react";
import { Ban, Check, Circle, CircleStop, Clock, OctagonAlert, TriangleAlert } from "lucide-react";
import type { Agent, ApiError, Approval } from "../../api/bindings";
import { asApiError, useCore } from "../../core/core";
import { errorText, useT, type MessageKey, type T } from "../../i18n";
import { fmtTime } from "../../lib/format";
import { usePrefs } from "../../lib/prefs";
import { cn } from "../../lib/utils";
import { Button } from "../../components/ui/button";

/** Only the default agent, or the first active one, when nothing else is known. */
export function defaultAgent(agents?: Agent[]) {
  return agents?.find((a) => a.is_default && !a.archived_at) ?? agents?.find((a) => !a.archived_at);
}

/** The agent of a thread: its `agent_id`, or the default agent for an M1 thread without one. */
export function agentOf(agents: Agent[] | undefined, id: string | null | undefined) {
  return id ? agents?.find((a) => a.id === id) : agents?.find((a) => a.is_default);
}

/** `mcp:<server>/<tool>` → its parts. */
export function mcpParts(resource: string) {
  const [server = "", tool = ""] = resource.replace(/^mcp:/, "").split("/");
  return { server, tool };
}

/** Card title, verb + object (design 5.8). Built from the core's fields, never from the agent's text. */
export function approvalTitle(t: T, a: Approval, agent: string) {
  const count = a.resources.length;
  switch (a.action) {
    case "delete":
      return t("approval.title.delete", { agent, count });
    case "write_outside":
      return t("approval.title.writeOutside", { agent, count });
    case "write_protected":
      return t("approval.title.writeProtected", { agent, count });
    case "exec_unlisted":
      return t("approval.title.exec", { agent });
    case "exec_network":
      return t("approval.title.execNetwork", { agent });
    case "mcp_tool":
      return t("approval.title.mcp", { agent, ...mcpParts(a.resources[0] ?? "") });
  }
}

const RISK = { low: Circle, medium: TriangleAlert, high: OctagonAlert };
const RISK_COLOR = { low: "text-muted", medium: "text-warning", high: "text-destructive" };
const base = (p: string) => p.split("/").pop() || p;
/** "Sempre em <scope>" only when the scope fits; else the short label and the scope goes to the native dialog. */
const SCOPE_FITS = 40;

/** Focuses the card's title (Ctrl+Shift+A, the jump pill): never a button, so Enter cannot approve by reflex. */
export function focusApproval(id: string) {
  const el = document.querySelector<HTMLElement>(`[data-approval="${CSS.escape(id)}"] [data-approval-focus]`);
  if (!el) return false;
  el.scrollIntoView({ block: "center", behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" });
  el.focus();
  return true;
}

/**
 * Design 5.8, inside the agent's reply. Pending: the full request with three buttons and the
 * deadline. "Aprovar uma vez" and "Sempre" open the host's native dialog (D-11), so the card waits
 * with "Confirme na janela do sistema…"; cancelling it brings the card back. Decided: one line.
 */
export function ApprovalCard({ approval: a, agent, announce }: { approval: Approval; agent: string; announce: (text: string) => void }) {
  const t = useT();
  const { lang } = usePrefs();
  const core = useCore();
  const headingId = useId();
  const [confirming, setConfirming] = useState(false);
  const [always, setAlways] = useState(false);
  const [error, setError] = useState<ApiError>();
  const title = approvalTitle(t, a, agent);

  async function decide(decision: "once" | "always" | "deny") {
    setError(undefined);
    if (decision !== "deny") setConfirming(true);
    try {
      const decided = await core.api.approvalDecide({ approval_id: a.id, decision });
      setAlways(decision === "always");
      core.rememberApprovals([decided]);
      announce(t(decision === "deny" ? "a11y.approval.denied" : "a11y.approval.approved"));
      setTimeout(() => document.querySelector<HTMLElement>(`[data-approval="${CSS.escape(a.id)}"] [data-approval-focus]`)?.focus(), 0);
    } catch (e) {
      const ae = asApiError(e);
      if (ae.code === "confirmation_cancelled") announce(t("perms.cancelled"));
      else setError(ae);
      if (ae.code === "approval_already_decided" || ae.code === "approval_expired" || ae.code === "approval_not_found") void core.reloadApprovals();
    } finally {
      setConfirming(false);
    }
  }

  if (a.status !== "pending") {
    const time = a.decided_at ? t("approval.at", { time: fmtTime(a.decided_at, lang) }) : "";
    const [Icon, text]: [typeof Check, string] =
      a.status === "approved"
        ? [Check, t(always ? "approval.approvedAlways" : "approval.approved")]
        : a.status === "denied"
          ? [Ban, t("approval.denied")]
          : a.status === "expired"
            ? [Clock, t("approval.expired")]
            : [CircleStop, t("approval.cancelled")];
    return (
      <p data-approval={a.id} className="flex flex-wrap items-center gap-x-2 text-sm text-muted">
        <span data-approval-focus tabIndex={-1} className="inline-flex items-center gap-1 text-foreground">
          <Icon aria-hidden className="size-4" />
          {text}
        </span>
        <span>· {title}</span>
        {time && <span className="tabular">· {time}</span>}
      </p>
    );
  }

  const RiskIcon = RISK[a.risk];
  const command = a.action === "exec_unlisted" || a.action === "exec_network";
  const offerAlways = !!a.always_scope && !(a.risk === "high" && a.risk_reasons.includes("taint"));
  const alwaysLabel = a.always_scope && a.always_scope.length <= SCOPE_FITS ? t("approval.always", { scope: a.always_scope }) : t("approval.always.short");
  const reasons = a.risk_reasons.length ? a.risk_reasons.map((r) => t(`approval.risk.reason.${r}` as MessageKey)) : a.risk === "low" ? [t("approval.risk.reason.inside")] : [];
  const items = a.items ?? [];
  const changes = items.filter((i) => i.content !== null);
  const files = command || a.action === "mcp_tool" ? [] : a.resources;
  const full = (button: string) => t("approval.buttonFull", { button, title });

  return (
    <section
      data-approval={a.id}
      data-region
      aria-labelledby={headingId}
      aria-busy={confirming || undefined}
      // The 3 px left edge in --primary is a reinforcement, never the only cue (5.8).
      style={{ borderLeftColor: "var(--primary)" }}
      className="anim-card flex flex-col gap-3 rounded-md border border-l-[3px] border-border-strong bg-surface p-4"
    >
      <h4 id={headingId} data-approval-focus tabIndex={-1} className="font-semibold">
        {title}
      </h4>
      <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
        {(a.folder || command || a.action === "mcp_tool") && (
          <>
            <dt className="text-muted">{t("approval.where")}</dt>
            <dd className="min-w-0">
              {command ? (
                <ul className="flex flex-col gap-2">
                  {items.map((i, n) => (
                    <li key={n}>
                      <pre className="whitespace-pre-wrap break-all rounded-sm bg-sunken px-2 py-1 font-mono text-sm">{i.resource}</pre>
                      <span className="text-xs text-muted">
                        {i.folder && <span className="font-mono">{t("approval.runsIn", { folder: i.folder })} · </span>}
                        <span className={cn(i.network && "font-medium text-warning")}>{t(i.network ? "approval.network.on" : "approval.network.off")}</span>
                      </span>
                    </li>
                  ))}
                </ul>
              ) : a.action === "mcp_tool" ? (
                <span className="font-mono">{a.resources.join(", ")}</span>
              ) : (
                <>
                  {a.folder && <span className="block break-all font-mono">{a.folder}</span>}
                  <span className="break-all font-mono text-muted">{files.slice(0, 5).map(base).join(", ")}</span>
                  {files.length > 5 && (
                    <details className="text-muted">
                      <summary className="cursor-pointer">{t("approval.more", { count: files.length - 5 })}</summary>
                      <ul className="font-mono">
                        {files.map((f) => (
                          <li key={f} className="break-all">
                            {f}
                          </li>
                        ))}
                      </ul>
                    </details>
                  )}
                </>
              )}
            </dd>
          </>
        )}
        {changes.length > 0 && (
          <>
            <dt className="text-muted">{t("approval.content")}</dt>
            <dd className="flex min-w-0 flex-col gap-2">
              {changes.map((i, n) => {
                const label = t(`approval.kind.${i.kind}` as MessageKey, { name: i.resource });
                return (
                  <div key={n}>
                    <span className="break-all">{label}</span>
                    {/* Plain text from the core: "- " out, "+ " in. Focusable, so the keyboard can scroll it. */}
                    <pre tabIndex={0} role="group" aria-label={label} className="mt-1 max-h-60 overflow-auto whitespace-pre-wrap rounded-sm bg-sunken px-2 py-1 font-mono text-xs [overflow-wrap:anywhere]">
                      {i.content}
                    </pre>
                    {i.hidden_bytes > 0 && <p className="mt-1 font-medium text-warning">{t("approval.hidden", { bytes: i.hidden_bytes })}</p>}
                  </div>
                );
              })}
            </dd>
          </>
        )}
        {a.agent_reason && (
          <>
            <dt className="text-muted">{t("approval.why")}</dt>
            <dd>
              <span className="sr-only">{t("approval.whyHidden")} </span>
              <q className="italic">{a.agent_reason}</q>
            </dd>
          </>
        )}
        <dt className="text-muted">{t("approval.risk")}</dt>
        <dd className="flex items-start gap-1">
          <RiskIcon aria-hidden className={cn("mt-0.5 size-4 shrink-0", RISK_COLOR[a.risk])} />
          <span>
            <span className="font-medium">{t(`approval.risk.${a.risk}`)}</span>
            {reasons.length > 0 && ` · ${reasons.join("; ")}`}
          </span>
        </dd>
      </dl>
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {errorText(t, error)}
        </p>
      )}
      {confirming ? (
        <p role="status" className="text-sm text-muted">
          {t("approval.confirming")}
        </p>
      ) : null}
      {/* No default button: Enter without focus on one does nothing (5.8). Denied last. */}
      <div className="flex flex-col gap-2 min-[480px]:flex-row min-[480px]:flex-wrap">
        <Button variant="primary" disabled={confirming} aria-label={full(t("approval.once"))} onClick={() => void decide("once")}>
          {t("approval.once")}
        </Button>
        {offerAlways && (
          <Button disabled={confirming} aria-label={full(alwaysLabel)} onClick={() => void decide("always")} className="max-w-full">
            <span className="truncate">{alwaysLabel}</span>
          </Button>
        )}
        <Button variant="ghost" disabled={confirming} aria-label={full(t("approval.deny"))} onClick={() => void decide("deny")}>
          {t("approval.deny")}
        </Button>
      </div>
      <p className="text-xs text-muted">{t("approval.expires", { time: fmtTime(a.expires_at, lang) })}</p>
    </section>
  );
}
