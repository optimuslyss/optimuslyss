import { lazy, memo, Suspense, useEffect, useState, type ReactNode } from "react";
import * as Pop from "@radix-ui/react-popover";
import { Check, CircleStop, Copy, Info, TriangleAlert } from "lucide-react";
import type { Agent, ApiError, Message, ModelRef, ReasoningEffort, Turn } from "../../api/bindings";
import { findModel, isActive, useCore } from "../../core/core";
import { useLive } from "../../core/stream";
import { errorText, useT, type MessageKey, type T } from "../../i18n";
import { fmtMoney, fmtTime, fmtTokens } from "../../lib/format";
import { usePrefs, type Lang } from "../../lib/prefs";
import { hostOf, vendorName } from "../../lib/vendor";
import { IconButton, popoverClass } from "../../components/ui/misc";
import { AgentAvatar } from "../../components/agent-avatar";
import { ToolSteps } from "./ToolSteps";

// Markdown (react-markdown + remark-gfm) is its own chunk: loaded with the first reply shown.
const Markdown = lazy(() => import("./Markdown").then((m) => ({ default: m.Markdown })));

const SLOW_MS = 30_000;
const msUntilSlow = (createdAt: string) => Math.max(0, Date.parse(createdAt) + SLOW_MS - Date.now());

export function levelText(t: T, level: ReasoningEffort | string) {
  const known = ["off", "low", "medium", "high"];
  return known.includes(level) ? t(`reasoning.level.${level}` as MessageKey) : level;
}

/** Display name of a model ref: catalog label, or the raw id when the model left the list. */
export function useModelName() {
  const core = useCore();
  const t = useT();
  return (ref: ModelRef | null | undefined, withVendor = false) => {
    if (!ref) return "";
    const found = findModel(core, ref);
    const name = found?.model?.label ?? ref.model_id;
    const p = found?.provider;
    return withVendor && p && (p.kind === "local" || p.vendor === "openai_compat") ? `${name} (${vendorName(p.vendor, t)})` : name;
  };
}

export const UserMessage = memo(function UserMessage({ message }: { message: Message }) {
  const t = useT();
  const { lang } = usePrefs();
  const time = fmtTime(message.created_at, lang);
  return (
    <article className="flex flex-col gap-1">
      <h3 className="sr-only">{t("chat.msg.heading.user", { time })}</h3>
      <div aria-hidden className="flex justify-end gap-2 text-xs text-muted">
        <span className="font-medium">{t("chat.msg.you")}</span>
        <span className="tabular">{time}</span>
      </div>
      <div className="max-w-[85%] self-end whitespace-pre-wrap rounded-xl border border-border bg-surface px-3.5 py-2 text-md wrap-anywhere">{message.text}</div>
    </article>
  );
});

export type ErrorAction = { label: string; run: () => void };

/**
 * An agent reply in any state of design §3.2. A running turn reads its text from the
 * stream store (one render per frame); a finished one is plain props, memoized.
 */
export function AgentMessage({
  message,
  agent,
  errorActions,
  announce,
}: {
  message: Message;
  /** The thread's agent (M2): its avatar and name head the reply (design 5.10.2). */
  agent?: Agent;
  errorActions?: (e: ApiError) => ErrorAction[];
  announce: (text: string) => void;
}) {
  const t = useT();
  const { lang } = usePrefs();
  const core = useCore();
  const name = useModelName();
  const turn = message.turn;
  const status = (turn && core.taskStatus[turn.task_id]) ?? turn?.status;
  const running = isActive(status);
  const live = useLive(core.streams, running ? turn?.task_id : undefined);
  const [slow, setSlow] = useState(false);
  const found = findModel(core, turn?.model);
  const vendor = found?.provider ? vendorName(found.provider.vendor, t) : "";
  const isLocal = found?.provider?.kind === "local" || turn?.billing === "local";

  const useLiveText = live && !live.gap && live.text.length >= message.text.length;
  const text = useLiveText ? live.text : message.text;
  const reasoning = live && !live.gap && live.reasoning.length >= (message.reasoning_text?.length ?? 0) ? live.reasoning : (message.reasoning_text ?? "");
  const saved = turn?.tools ?? [];
  const steps = live && !live.gap && live.tools.length >= saved.length ? live.tools : saved;
  const waiting = running && !text && !reasoning && !steps.length && !live?.gap;

  useEffect(() => {
    if (!waiting) return;
    const id = setTimeout(() => {
      setSlow(true);
      announce(t(isLocal ? "chat.msg.slowLocal" : "chat.msg.slow", { vendor }));
    }, msUntilSlow(message.created_at));
    return () => clearTimeout(id);
  }, [waiting, message.created_at, announce, t, isLocal, vendor]);

  const time = fmtTime(message.created_at, lang);
  const model = name(turn?.model, true);
  const seconds = live?.reasoningAt !== undefined && live.textAt !== undefined ? Math.max(1, Math.round((live.textAt - live.reasoningAt) / 1000)) : undefined;

  return (
    <article className="flex flex-col gap-2" aria-busy={running || undefined}>
      <h3 className="sr-only">{agent ? t("chat.msg.heading.agentNamed", { agent: agent.name, model, time }) : t("chat.msg.heading.agent", { model, time })}</h3>
      <div aria-hidden className="flex justify-between gap-2 text-xs text-muted">
        <span className="flex min-w-0 items-center gap-1.5">
          {agent && (
            <>
              <AgentAvatar agent={agent} size={24} mood={turn?.status === "waiting_approval" ? "waiting" : running ? "working" : "idle"} />
              <span className="font-medium text-foreground">{agent.name}</span>
            </>
          )}
          <span className={agent ? undefined : "font-medium"}>
            {model}
            {turn?.reasoning && found?.model?.reasoning_levels.length ? ` · ${t("chat.msg.reasoningLevel", { level: levelText(t, turn.reasoning) })}` : ""}
          </span>
        </span>
        <span className="tabular">{time}</span>
      </div>
      {reasoning && (
        <details className="text-sm">
          <summary className="cursor-pointer text-muted">
            {running && !text ? t("chat.msg.reasoning.live") : seconds ? t("chat.msg.reasoning", { seconds }) : t("chat.msg.reasoningPlain")}
          </summary>
          <p className="mt-1 whitespace-pre-wrap text-muted">{reasoning}</p>
        </details>
      )}
      <ToolSteps steps={steps} agent={agent} approvals={core.approvals} announce={announce} />
      {waiting && status === "waiting_slot" && (
        <p className="text-muted" role="status">
          {t("chat.msg.waitingSlot", { vendor, limit: String((found?.provider && core.slots[found.provider.vendor]?.limit) ?? "") })}
        </p>
      )}
      {waiting && status !== "waiting_slot" && (
        <p className="text-muted">
          {t("chat.msg.thinking")}{" "}
          <span aria-hidden>
            <span className="thinking-dot">●</span>
            <span className="thinking-dot">●</span>
            <span className="thinking-dot">●</span>
          </span>
          {slow && <span className="mt-1 block">{t(isLocal ? "chat.msg.slowLocal" : "chat.msg.slow", { vendor })}</span>}
        </p>
      )}
      {text && (
        <div>
          <Suspense fallback={<p className="whitespace-pre-wrap text-md">{text}</p>}>
            <Markdown text={text} />
          </Suspense>
          {running && !live?.gap && (
            <span aria-hidden className="stream-cursor">
              ▍
            </span>
          )}
        </div>
      )}
      {running && live?.gap && <p className="text-sm text-muted">{t("chat.msg.receiving")}</p>}
      {turn?.status === "cancelled" && (
        <p className="inline-flex items-center gap-1 text-sm text-muted">
          <CircleStop aria-hidden className="size-4" /> {t("chat.msg.stopped")}
        </p>
      )}
      {turn?.status === "failed" && text && <p className="text-sm text-muted">{t("chat.msg.incomplete")}</p>}
      {turn?.status === "failed" && turn.error && (
        <ErrorBlock
          error={turn.error}
          text={errorText(t, turn.error, { vendor, model, host: hostOf(found?.provider?.base_url ?? null) || vendor, address: found?.provider?.base_url ?? "" })}
          actions={errorActions?.(turn.error) ?? []}
        />
      )}
      {turn && !running && <UsageFooter turn={turn} text={text} lang={lang} />}
    </article>
  );
}

function ErrorBlock({ text, actions }: { error: ApiError; text: string; actions: ErrorAction[] }) {
  return (
    <div role="alert" className="flex items-start gap-2 rounded-md bg-danger-soft px-3 py-2">
      <TriangleAlert aria-hidden className="mt-0.5 size-4 shrink-0 text-destructive" />
      <div className="flex flex-col gap-2">
        <p>{text}</p>
        {actions.length > 0 && (
          <div className="flex flex-wrap gap-2">
            {actions.map((a) => (
              <button key={a.label} type="button" onClick={a.run} className="h-control-sm rounded-md border border-border-strong bg-surface px-2 text-sm font-medium hover:bg-sunken">
                {a.label}
              </button>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

/** Cost of a turn as the footer says it (design §5.6.3, plan: USD only in M1). */
export function costText(t: T, turn: Pick<Turn, "billing" | "est_cost_musd">, lang: Lang, precise = false) {
  if (turn.billing === "local") return t("chat.msg.usage.local", { cost: fmtMoney(0, lang, precise) });
  if (turn.est_cost_musd === null) return t("chat.msg.usage.unknownCost");
  return fmtMoney(turn.est_cost_musd, lang, precise);
}

function UsageFooter({ turn, text, lang }: { turn: Turn; text: string; lang: Lang }) {
  const t = useT();
  const [copied, setCopied] = useState(false);
  const usage = turn.usage;
  return (
    <div className="tabular flex flex-wrap items-center gap-x-2 text-xs text-muted">
      <span>
        {usage
          ? t("chat.msg.usage", { input: fmtTokens(usage.input, lang), output: fmtTokens(usage.output, lang), cost: costText(t, turn, lang) })
          : t("chat.msg.usage.noTokens")}
      </span>
      {text && (
        <IconButton
          label={t("chat.msg.copy")}
          onClick={() => {
            void navigator.clipboard?.writeText(text);
            setCopied(true);
            setTimeout(() => setCopied(false), 1500);
          }}
        >
          {copied ? <Check aria-hidden /> : <Copy aria-hidden />}
        </IconButton>
      )}
      <span role="status" className="sr-only">
        {copied ? t("chat.msg.copied") : ""}
      </span>
      <UsageDetails turn={turn} lang={lang} />
    </div>
  );
}

function UsageDetails({ turn, lang }: { turn: Turn; lang: Lang }) {
  const t = useT();
  const core = useCore();
  const name = useModelName();
  const found = findModel(core, turn.model);
  const u = turn.usage;
  const row = (label: string, value: ReactNode) => (
    <>
      <dt className="text-muted">{label}</dt>
      <dd className="tabular text-right">{value}</dd>
    </>
  );
  return (
    <Pop.Root>
      <Pop.Trigger asChild>
        <IconButton label={t("chat.msg.details")}>
          <Info aria-hidden />
        </IconButton>
      </Pop.Trigger>
      <Pop.Portal>
        <Pop.Content sideOffset={4} className={`${popoverClass} w-72 p-3 text-sm`}>
          <dl className="grid grid-cols-[1fr_auto] gap-x-4 gap-y-1">
            {row(t("usage.detail.model"), name(turn.model))}
            {row(t("usage.detail.provider"), found?.provider?.label ?? turn.model.provider_id)}
            {turn.reasoning && row(t("usage.detail.reasoning"), levelText(t, turn.reasoning))}
            {u && row(t("usage.detail.input"), fmtTokens(u.input, lang))}
            {u &&
              row(
                t("usage.detail.output"),
                <>
                  {fmtTokens(u.output, lang)}
                  {u.reasoning > 0 && <span className="block text-xs text-muted">{t("usage.detail.outputReasoning", { count: u.reasoning })}</span>}
                </>,
              )}
            {u && row(t("usage.detail.cacheRead"), fmtTokens(u.cache_read, lang))}
            {u && row(t("usage.detail.cacheWrite"), fmtTokens(u.cache_write, lang))}
            {row(t("usage.detail.duration"), t("usage.detail.durationValue", { seconds: Math.round(turn.duration_ms / 100) / 10 }))}
            {u && row(t("usage.detail.cost"), costText(t, turn, lang, true))}
            {turn.price_version && row(t("usage.detail.priceTable"), t("usage.detail.priceTableValue", { version: turn.price_version }))}
          </dl>
          <p className="mt-2 text-xs text-muted">{t("usage.detail.disclaimer")}</p>
        </Pop.Content>
      </Pop.Portal>
    </Pop.Root>
  );
}
