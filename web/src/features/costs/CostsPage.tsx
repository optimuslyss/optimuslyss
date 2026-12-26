import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { CircleHelp } from "lucide-react";
import type { ApiError, UsageRow, UsageSummary } from "../../api/bindings";
import { asApiError, useCore, useCoreEvent } from "../../core/core";
import { useT, type MessageKey } from "../../i18n";
import { fmtDate, fmtMoney, fmtTokens, localDay } from "../../lib/format";
import { usePrefs } from "../../lib/prefs";
import { navigate } from "../../lib/router";
import { cn } from "../../lib/utils";
import { ContentHeader, ListHeader, ListLayout } from "../../app/layout";
import { useTitle } from "../../app/shell-context";
import { Button } from "../../components/ui/button";
import { Badge, Hint, Skeleton } from "../../components/ui/misc";

type Period = "today" | "7d" | "30d" | "month";
const PERIODS: Period[] = ["today", "7d", "30d", "month"];

/** Local calendar days of a period, both inclusive (plan D8). */
export function periodRange(p: Period, now = new Date()) {
  const from = new Date(now);
  if (p === "7d") from.setDate(from.getDate() - 6);
  if (p === "30d") from.setDate(from.getDate() - 29);
  if (p === "month") from.setDate(1);
  return { from: localDay(from), to: localDay(now) };
}

type Data = { days: UsageSummary; models: UsageSummary };

export function totals(rows: UsageRow[]) {
  const sum = (k: keyof UsageRow) => rows.reduce((n, r) => n + ((r[k] as number) ?? 0), 0);
  return {
    cost: sum("est_cost_musd"),
    input: sum("input_tokens"),
    output: sum("output_tokens"),
    cacheRead: sum("cache_read_tokens"),
    cacheWrite: sum("cache_write_tokens"),
    reasoning: sum("reasoning_tokens"),
  };
}

export function CostsPage() {
  const t = useT();
  const { lang } = usePrefs();
  const core = useCore();
  const [period, setPeriod] = useState<Period>("7d");
  const [data, setData] = useState<Data>();
  const [never, setNever] = useState(false);
  const [error, setError] = useState<ApiError>();
  useTitle(t("costs.title"));

  const load = useCallback(async () => {
    const range = periodRange(period);
    const base = { ...range, utc_offset_minutes: -new Date().getTimezoneOffset() };
    try {
      const [days, models] = await Promise.all([
        core.api.usageSummary({ ...base, group_by: ["day"] }),
        core.api.usageSummary({ ...base, group_by: ["provider", "model"] }),
      ]);
      if (!days.rows.length) {
        const all = await core.api.usageSummary({ ...base, from: "1970-01-01", group_by: ["day"] });
        setNever(all.rows.length === 0);
      }
      setData({ days, models });
      setError(undefined);
    } catch (e) {
      setError(asApiError(e));
    }
  }, [core.api, period]);

  useEffect(() => {
    // State is set in the promise callbacks, after the effect body.
    const t = setTimeout(() => void load(), 0);
    return () => clearTimeout(t);
  }, [load]);

  // Live refresh on new usage, at most once every 2 s (design §5.7).
  const last = useRef(0);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  useCoreEvent((e) => {
    if (e.data.kind !== "usage_recorded") return;
    clearTimeout(timer.current);
    timer.current = setTimeout(() => {
      last.current = Date.now();
      void load();
    }, Math.max(0, last.current + 2000 - Date.now()));
  });

  const providerOf = (id: string | null) => core.providers?.find((p) => p.id === id);
  const isLocal = (r: UsageRow) => providerOf(r.provider_id)?.kind === "local" || !!r.provider_id?.startsWith("loc_");

  const list = (
    <div data-region className="flex min-h-0 flex-1 flex-col">
      <ListHeader title={t("costs.title")} />
      <fieldset className="flex flex-col p-2">
        <legend className="px-2 pb-1 pt-2 text-xs text-muted">{t("costs.period")}</legend>
        {PERIODS.map((p) => (
          <label
            key={p}
            className={cn(
              "cursor-pointer rounded-md px-2 py-1.5 hover:bg-background has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-ring",
              p === period && "bg-accent-soft hover:bg-accent-soft",
            )}
          >
            <input type="radio" name="period" value={p} checked={p === period} onChange={() => setPeriod(p)} className="sr-only" />
            {t(`costs.period.${p}` as MessageKey)}
          </label>
        ))}
      </fieldset>
    </div>
  );

  return (
    <ListLayout list={list} listTitle={t("costs.period")}>
      <ContentHeader>
        <h1 className="font-semibold">{t("costs.title")}</h1>
        <span className="text-muted">{t(`costs.period.${period}` as MessageKey)}</span>
      </ContentHeader>
      <main id="main" tabIndex={-1} data-region className="flex-1 overflow-y-auto p-6">
        <div className="mx-auto flex max-w-5xl flex-col gap-6">
          {error ? (
            <div className="flex flex-col items-start gap-2">
              <p>{t("costs.loadError")}</p>
              <Button size="sm" onClick={() => void load()}>
                {t("common.retry")}
              </Button>
            </div>
          ) : !data ? (
            <div className="flex flex-col gap-4">
              <div className="grid grid-cols-2 gap-3 md:grid-cols-5">
                {Array.from({ length: 5 }, (_, i) => (
                  <Skeleton key={i} className="h-20" />
                ))}
              </div>
              <Skeleton className="h-40" />
            </div>
          ) : (
            <Content data={data} never={never} period={period} setPeriod={setPeriod} isLocal={isLocal} providerOf={providerOf} lang={lang} />
          )}
        </div>
      </main>
    </ListLayout>
  );
}

function Content({
  data,
  never,
  period,
  setPeriod,
  isLocal,
  providerOf,
  lang,
}: {
  data: Data;
  never: boolean;
  period: Period;
  setPeriod: (p: Period) => void;
  isLocal: (r: UsageRow) => boolean;
  providerOf: (id: string | null) => { label: string } | undefined;
  lang: "pt-BR" | "en";
}) {
  const t = useT();
  const core = useCore();
  const sum = totals(data.days.rows);
  const empty = data.days.rows.length === 0;
  const unknownModels = data.models.rows.filter((r) => r.unpriced_turns > 0).length;
  const onlyLocal = !empty && data.models.rows.every(isLocal);
  const asOf = data.days.prices_as_of ?? data.models.prices_as_of;
  const versions = [...new Set([...data.days.price_versions, ...data.models.price_versions])];
  const money = (musd: number) => fmtMoney(musd, lang);
  const modelName = (r: UsageRow) => {
    const list = r.provider_id ? core.models[r.provider_id] : undefined;
    return (list && "models" in list ? list.models.find((m) => m.id === r.model_id)?.label : undefined) ?? r.model_id ?? "";
  };
  const dash = "—";

  const tile = (label: string, value: string, extra?: ReactNode) => (
    <div className="rounded-lg border border-border bg-surface p-3">
      <dt className="text-xs text-muted">{label}</dt>
      <dd className="tabular text-xl">{value}</dd>
      {extra && <dd className="text-xs text-muted">{extra}</dd>}
    </div>
  );

  const groups = new Map<string, UsageRow[]>();
  for (const r of data.models.rows) groups.set(r.provider_id ?? "", [...(groups.get(r.provider_id ?? "") ?? []), r]);
  const byCost = (a: UsageRow, b: UsageRow) => Number(a.unpriced_turns > 0) - Number(b.unpriced_turns > 0) || b.est_cost_musd - a.est_cost_musd;
  const sortedGroups = [...groups].sort(([, a], [, b]) => totals(b).cost - totals(a).cost);
  const maxDay = Math.max(1, ...data.days.rows.map((r) => r.est_cost_musd));
  const days = [...data.days.rows].sort((a, b) => (b.day ?? "").localeCompare(a.day ?? ""));

  const costCell = (r: UsageRow) => {
    if (isLocal(r))
      return (
        <span className="inline-flex items-center gap-1">
          {money(0)} <Badge>{t("costs.local")}</Badge>
        </span>
      );
    if (r.unpriced_turns > 0 && r.est_cost_musd === 0) {
      const detail = t("costs.unknown.detail", { model: modelName(r), date: asOf ? fmtDate(asOf, lang) : "" });
      return (
        <Hint text={detail}>
          <span tabIndex={0} className="inline-flex items-center gap-1 text-muted">
            <CircleHelp aria-hidden className="size-4" />
            {t("costs.unknown")}
            <span className="sr-only">{detail}</span>
          </span>
        </Hint>
      );
    }
    return money(r.est_cost_musd);
  };

  return (
    <>
      <dl className="grid grid-cols-2 gap-3 md:grid-cols-5">
        {tile(
          t("costs.summary.cost"),
          empty ? dash : money(sum.cost),
          !empty &&
            (unknownModels > 0 ? (
              <span className="inline-flex items-center gap-1">
                <CircleHelp aria-hidden className="size-3" />
                {t("costs.summary.unknown", { count: unknownModels })}
              </span>
            ) : onlyLocal ? (
              t("costs.summary.onlyLocal")
            ) : undefined),
        )}
        {tile(t("costs.summary.input"), empty ? dash : fmtTokens(sum.input, lang), !empty && t("costs.summary.tokens"))}
        {tile(t("costs.summary.output"), empty ? dash : fmtTokens(sum.output, lang), !empty && t("costs.summary.tokens"))}
        {tile(
          t("costs.summary.cache"),
          empty ? dash : t("costs.summary.cacheRead", { value: fmtTokens(sum.cacheRead, lang) }),
          !empty && t("costs.summary.cacheWrite", { value: fmtTokens(sum.cacheWrite, lang) }),
        )}
        {tile(t("costs.summary.reasoning"), empty ? dash : fmtTokens(sum.reasoning, lang), !empty && t("costs.summary.reasoningNote"))}
      </dl>

      {empty ? (
        <div className="flex flex-col items-start gap-2">
          <p>{never ? t("costs.empty.never") : t("costs.empty.period")}</p>
          {never ? (
            <Button size="sm" onClick={() => navigate({ page: "chat" })}>
              {t("costs.empty.never.cta")}
            </Button>
          ) : (
            period !== "30d" && (
              <Button size="sm" onClick={() => setPeriod("30d")}>
                {t("costs.empty.period.wider")}
              </Button>
            )
          )}
        </div>
      ) : (
        <>
          <section className="flex flex-col gap-2">
            <h2 className="text-lg font-semibold">{t("costs.byDay")}</h2>
            <div className="overflow-x-auto">
              <table className="tabular w-full text-sm">
                <thead className="text-left text-xs text-muted">
                  <tr className="[&>th]:py-1 [&>th]:pr-4 [&>th]:font-medium">
                    <th scope="col">{t("costs.col.day")}</th>
                    <th scope="col">{t("costs.col.cost")}</th>
                    <th scope="col" className="text-right">{t("costs.col.input")}</th>
                    <th scope="col" className="text-right">{t("costs.col.output")}</th>
                    <th scope="col" className="text-right">{t("costs.col.cache")}</th>
                    <th scope="col" className="text-right">{t("costs.col.reasoning")}</th>
                  </tr>
                </thead>
                <tbody>
                  {days.map((r) => (
                    <tr key={r.day} className="border-t border-border [&>td]:py-1.5 [&>td]:pr-4">
                      <th scope="row" className="py-1.5 pr-4 text-left font-normal">
                        {r.day && fmtDate(r.day, lang, { day: "2-digit", month: "2-digit", weekday: "short" })}
                      </th>
                      <td>
                        <span className="flex items-center gap-2">
                          {/* No bar at zero (issue #34): a 1 px minimum read as a stray mark before "US$ 0,00". */}
                          {r.est_cost_musd > 0 && (
                            <span data-cost-bar aria-hidden className="inline-block h-2 rounded-sm bg-primary" style={{ width: `${Math.max(1, (r.est_cost_musd / maxDay) * 120)}px` }} />
                          )}
                          {money(r.est_cost_musd)}
                          {r.unpriced_turns > 0 && (
                            <Hint text={t("costs.dayHasUnknown")}>
                              <span tabIndex={0} className="inline-flex text-muted">
                                <CircleHelp aria-hidden className="size-4" />
                                <span className="sr-only">{t("costs.dayHasUnknown")}</span>
                              </span>
                            </Hint>
                          )}
                        </span>
                      </td>
                      <td className="text-right">{fmtTokens(r.input_tokens, lang)}</td>
                      <td className="text-right">{fmtTokens(r.output_tokens, lang)}</td>
                      <td className="text-right" title={`${fmtTokens(r.cache_read_tokens, lang)} / ${fmtTokens(r.cache_write_tokens, lang)}`}>
                        {fmtTokens(r.cache_read_tokens + r.cache_write_tokens, lang)}
                      </td>
                      <td className="text-right">{fmtTokens(r.reasoning_tokens, lang)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </section>

          <section className="flex flex-col gap-2">
            <h2 className="text-lg font-semibold">{t("costs.byModel")}</h2>
            <div className="overflow-x-auto">
              <table className="tabular w-full text-sm">
                <thead className="text-left text-xs text-muted">
                  <tr className="[&>th]:py-1 [&>th]:pr-4 [&>th]:font-medium">
                    <th scope="col">{t("costs.col.model")}</th>
                    <th scope="col">{t("costs.col.provider")}</th>
                    <th scope="col" className="text-right">{t("costs.col.input")}</th>
                    <th scope="col" className="text-right">{t("costs.col.output")}</th>
                    <th scope="col" className="text-right">{t("costs.col.cache")}</th>
                    <th scope="col" className="text-right">{t("costs.col.reasoning")}</th>
                    <th scope="col" className="text-right">{t("costs.col.cost")}</th>
                  </tr>
                </thead>
                {sortedGroups.map(([pid, rows]) => {
                  const label = providerOf(pid)?.label ?? t("costs.removed");
                  const sub = totals(rows);
                  return (
                    <tbody key={pid}>
                      <tr className="border-t border-border bg-sunken text-xs uppercase text-muted">
                        <th scope="colgroup" colSpan={6} className="py-1 pl-1 text-left font-medium">
                          {label}
                        </th>
                        <td className="py-1 pr-4 text-right">{rows.every((r) => r.unpriced_turns > 0 && r.est_cost_musd === 0) ? "" : money(sub.cost)}</td>
                      </tr>
                      {[...rows].sort(byCost).map((r) => (
                        <tr key={`${pid}/${r.model_id}`} className="border-t border-border [&>td]:py-1.5 [&>td]:pr-4">
                          <th scope="row" className="py-1.5 pr-4 text-left font-normal">
                            {modelName(r)}
                          </th>
                          <td>{label}</td>
                          <td className="text-right">{fmtTokens(r.input_tokens, lang)}</td>
                          <td className="text-right">{fmtTokens(r.output_tokens, lang)}</td>
                          <td className="text-right" title={`${fmtTokens(r.cache_read_tokens, lang)} / ${fmtTokens(r.cache_write_tokens, lang)}`}>
                            {fmtTokens(r.cache_read_tokens + r.cache_write_tokens, lang)}
                          </td>
                          <td className="text-right">{fmtTokens(r.reasoning_tokens, lang)}</td>
                          <td className="text-right">{costCell(r)}</td>
                        </tr>
                      ))}
                    </tbody>
                  );
                })}
              </table>
            </div>
          </section>
        </>
      )}

      <footer className="border-t border-border pt-3 text-xs text-muted">
        {asOf &&
          (versions.length > 1
            ? t("costs.footer.pricesMany", { dates: versions.join(", ") })
            : t("costs.footer.prices", { date: fmtDate(asOf, lang) }))}{" "}
        {t("costs.footer.usd")}
      </footer>
    </>
  );
}
