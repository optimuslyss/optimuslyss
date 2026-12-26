import { useEffect, useState } from "react";
import { arrowNav } from "../../lib/keys";
import * as Menu from "@radix-ui/react-dropdown-menu";
import { CircleHelp, Ellipsis, Plus } from "lucide-react";
import type { CliLoginStarted, Model, ModelList, Provider } from "../../api/bindings";
import { asApiError, isUsable, useCore } from "../../core/core";
import { errorText, useT, type MessageKey } from "../../i18n";
import { fmtDate, fmtPricePerM, fmtTime, fmtTokens, isToday } from "../../lib/format";
import { showNotice, useNotice } from "../../lib/notice";
import { usePrefs } from "../../lib/prefs";
import { navigate } from "../../lib/router";
import { cn } from "../../lib/utils";
import { hasNoModels, hostOf, problemText, providerStatus, vendorName } from "../../lib/vendor";
import { ContentHeader, ListLayout, ListToggle } from "../../app/layout";
import { useShell, useTitle } from "../../app/shell-context";
import { Button } from "../../components/ui/button";
import { ConfirmDialog } from "../../components/ui/dialog";
import { Input } from "../../components/ui/field";
import { Banner, IconButton, menuItemClass, popoverClass, Skeleton, StatusLabel } from "../../components/ui/misc";
import { startChatWith } from "../chat/session";
import { CliPanel } from "./CliPanel";
import { ExternalLink } from "../../components/external-link";

export function ProvidersPage({ id }: { id?: string }) {
  const t = useT();
  const core = useCore();
  const shell = useShell();
  const notice = useNotice();
  const providers = core.providers ?? [];
  const selected = providers.find((p) => p.id === id);
  const ordered = [...providers.filter((p) => p.kind === "api"), ...providers.filter((p) => p.kind === "cli"), ...providers.filter((p) => p.kind === "local")];
  const tabbable = selected ? selected.id : ordered[0]?.id;
  const keyLost = core.vault?.state === "key_lost" || providers.some((p) => p.status === "key_lost");
  const clisPage = id === "clis";
  useTitle(selected?.label ?? (clisPage ? t("clis.title") : t("providers.title")));
  // Locals are probed on opening the app, on entering Provedores and on demand; never periodically (§5.4).
  const { scanLocal } = core;
  useEffect(() => {
    const timer = setTimeout(() => void scanLocal().catch(() => {}), 0);
    return () => clearTimeout(timer);
  }, [scanLocal]);

  const list = (
    <nav aria-label={t("providers.title")} data-region className="flex min-h-0 flex-1 flex-col">
      <div className="flex h-12 shrink-0 items-center justify-between border-b border-border px-4">
        <h2 className="font-semibold">{t("providers.title")}</h2>
        <IconButton label={t("providers.add")} onClick={() => shell.openAddProvider()} data-close-list>
          <Plus aria-hidden />
        </IconButton>
      </div>
      <div className="flex-1 overflow-y-auto p-2" onKeyDown={arrowNav}>
        <ProviderGroup title={t("providers.section.apiKey")} providers={providers.filter((p) => p.kind === "api")} active={id} tabbable={tabbable} />
        <ProviderGroup title={t("providers.section.cli")} providers={providers.filter((p) => p.kind === "cli")} active={id} tabbable={tabbable} />
        <ProviderGroup title={t("providers.section.local")} providers={providers.filter((p) => p.kind === "local")} active={id} tabbable={tabbable} />
        {!providers.some((p) => p.kind === "local") && <p className="px-2 py-1 text-xs text-muted">{t("providers.local.hint")}</p>}
      </div>
      <div className="flex flex-col gap-2 border-t border-border p-2">
        <Button className="w-full" onClick={() => navigate({ page: "providers", id: "clis" })} aria-current={clisPage ? "page" : undefined}>
          {t("clis.title")}
        </Button>
        <Button className="w-full" loading={core.scanning} onClick={() => void core.scanLocal()}>
          {t("providers.scanLocal")}
        </Button>
      </div>
    </nav>
  );

  return (
    <ListLayout list={list} listTitle={t("providers.title")}>
      <ContentHeader>
        <ListToggle label={t("nav.showProviders")} />
      </ContentHeader>
      <main id="main" tabIndex={-1} data-region className="flex-1 overflow-y-auto p-6">
        <div className="mx-auto flex max-w-content flex-col gap-4">
          {keyLost && <Banner tone="warning" live={false}>{t("vault.keyLost.banner")}</Banner>}
          {notice && (!notice.providerId || notice.providerId === id) && (
            <Banner tone={notice.tone} onDismiss={() => showNotice(undefined)}>
              {notice.text}
            </Banner>
          )}
          {clisPage ? (
            <CliPanel />
          ) : selected ? (
            <ProviderDetail key={selected.id} provider={selected} />
          ) : (
            <p className="text-muted">{providers.length ? t("providers.select") : t("providers.empty")}</p>
          )}
        </div>
      </main>
    </ListLayout>
  );
}

function ProviderGroup({ title, providers, active, tabbable }: { title: string; providers: Provider[]; active?: string; tabbable?: string }) {
  const t = useT();
  const core = useCore();
  if (!providers.length) return null;
  return (
    <section className="mb-3">
      <h2 className="px-2 py-1 text-xs font-medium uppercase text-muted">{title}</h2>
      <ul>
        {providers.map((p) => {
          const s = providerStatus(p, core.testing.includes(p.id), core.models[p.id]);
          return (
            <li key={p.id}>
              <a
                data-item
                href={`#/providers/${encodeURIComponent(p.id)}`}
                aria-current={p.id === active ? "page" : undefined}
                tabIndex={p.id === tabbable ? 0 : -1}
                className={cn("flex items-center justify-between gap-2 rounded-md px-2 py-1.5 hover:bg-background", p.id === active && "bg-accent-soft hover:bg-accent-soft")}
              >
                <span className="truncate">{p.label}</span>
                <StatusLabel status={s.status} text={t(s.label)} hideText />
              </a>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

function ProviderDetail({ provider: p }: { provider: Provider }) {
  const t = useT();
  const { lang } = usePrefs();
  const core = useCore();
  const shell = useShell();
  const [removing, setRemoving] = useState(false);
  const [removeBusy, setRemoveBusy] = useState(false);
  const testing = core.testing.includes(p.id);
  const list = core.models[p.id];
  const s = providerStatus(p, testing, list);
  const models = list && "models" in list ? list : undefined;
  const testedAt = core.testedAt[p.id];
  const vendor = vendorName(p.vendor, t);
  const local = p.kind === "local";
  const cli = p.kind === "cli";
  const noModels = !cli && hasNoModels(p, list);

  async function remove() {
    setRemoveBusy(true);
    try {
      const rest = (core.providers ?? []).filter((x) => x.id !== p.id);
      await core.removeProvider(p.id);
      setRemoving(false);
      showNotice({ tone: "info", text: t("providers.remove.done", { label: p.label }) });
      navigate({ page: "providers", id: rest[0]?.id }, true);
    } catch (e) {
      setRemoving(false);
      const err = asApiError(e);
      // Cancel in the core's native confirmation is a choice, not an error: nothing to say.
      if (err.code !== "cancelled_by_user") showNotice({ tone: "danger", text: errorText(t, err, { vendor }), providerId: p.id });
    } finally {
      setRemoveBusy(false);
    }
  }

  const first = models?.models[0];
  return (
    <>
      <div className="flex flex-col gap-2">
        <h1 className="text-xl font-semibold">{p.label}</h1>
        <div role="status" className="flex items-center gap-2 text-sm text-muted">
          <StatusLabel status={s.status} text={t(s.label)} />
          {testedAt && !testing && (
            <span>· {isToday(testedAt) ? t("providers.detail.testedAt", { time: fmtTime(testedAt, lang) }) : t("providers.detail.testedOn", { date: fmtDate(testedAt, lang) })}</span>
          )}
        </div>
        <div className="flex flex-wrap gap-2">
          {p.status === "key_lost" ? (
            <Button variant="primary" onClick={() => shell.openAddProvider(p.id)}>
              {t("vault.repaste")}
            </Button>
          ) : (
            <Button variant="primary" disabled={!isUsable(p) || !first} onClick={() => first && startChatWith({ provider_id: p.id, model_id: first.id })}>
              {t("providers.detail.startChat")}
            </Button>
          )}
          <Button loading={testing} onClick={() => void core.testProvider(p.id)}>
            {t(testing ? "providers.detail.testing" : cli ? "clis.verify" : "providers.detail.test")}
          </Button>
          <Menu.Root>
            <Menu.Trigger asChild>
              <Button size="icon" variant="ghost" aria-label={t("providers.detail.more")}>
                <Ellipsis aria-hidden />
              </Button>
            </Menu.Trigger>
            <Menu.Portal>
              <Menu.Content align="end" sideOffset={4} className={popoverClass}>
                {local ? (
                  <Menu.Item className={menuItemClass} onSelect={shell.openLocalAddress}>
                    {t("providers.detail.changeAddress")}
                  </Menu.Item>
                ) : (
                  <Menu.Item className={cn(menuItemClass, "text-destructive")} onSelect={() => setRemoving(true)}>
                    {t("providers.detail.remove")}
                  </Menu.Item>
                )}
              </Menu.Content>
            </Menu.Portal>
          </Menu.Root>
        </div>
      </div>

      {cli && <CliLoginHelp provider={p} testing={testing} />}
      {p.status === "detected" && !cli && (
        <Banner
          tone="info"
          live={false}
          actions={
            <Button size="sm" loading={testing} onClick={() => void core.testProvider(p.id)}>
              {t("providers.detail.confirmLocal.cta")}
            </Button>
          }
        >
          {t("providers.detail.confirmLocal")}
        </Banner>
      )}
      {(p.status === "error" || noModels) && !testing && !cli && (
        <Banner
          tone={noModels ? "warning" : "danger"}
          live={false}
          actions={
            noModels ? (
              <Button size="sm" onClick={() => void core.testProvider(p.id)}>
                {t("onboarding.local.retry")}
              </Button>
            ) : local ? (
              <Button size="sm" loading={core.scanning} onClick={() => void core.scanLocal()}>
                {t("onboarding.local.retry")}
              </Button>
            ) : (
              <>
                <Button size="sm" onClick={() => void core.testProvider(p.id)}>
                  {t("providers.detail.test")}
                </Button>
                <Button size="sm" onClick={() => setRemoving(true)}>
                  {t("providers.detail.removeAndAdd")}
                </Button>
              </>
            )
          }
        >
          {noModels ? t("errors.local_no_models", { host: hostOf(p.base_url) }) : problemText(p, t)}
        </Banner>
      )}

      <dl className="grid grid-cols-[max-content_1fr] gap-x-6 gap-y-1 border-y border-border py-3">
        <dt className="text-muted">{t("providers.field.vendor")}</dt>
        <dd>{vendor}</dd>
        {p.base_url && (p.vendor === "openai_compat" || local) && (
          <>
            <dt className="text-muted">{t("providers.field.baseUrl")}</dt>
            <dd className="select-text font-mono text-sm">{p.base_url}</dd>
          </>
        )}
        {p.key_hint && (
          <>
            <dt className="text-muted">{t("providers.field.key")}</dt>
            <dd className="font-mono text-sm">••••{p.key_hint}</dd>
          </>
        )}
        {p.cli && (
          <>
            <dt className="text-muted">{t("clis.field.version")}</dt>
            <dd className="font-mono text-sm">{p.cli.version ?? t("clis.noVersion")}</dd>
            <dt className="text-muted">{t("clis.field.integrity")}</dt>
            <dd>{t(`clis.integrity.${p.cli.integrity}` as MessageKey)}</dd>
            <dt className="text-muted">{t("clis.field.login")}</dt>
            <dd>{t(`clis.auth.${p.cli.auth_state}` as MessageKey)}</dd>
            <dt className="text-muted">{t("clis.field.path")}</dt>
            <dd className="select-text break-all font-mono text-xs">{p.cli.exe_path}</dd>
            {p.cli.terms_read_at && (
              <>
                <dt className="text-muted">{t("clis.field.terms")}</dt>
                <dd>{fmtDate(p.cli.terms_read_at, lang)}</dd>
              </>
            )}
          </>
        )}
      </dl>

      {isUsable(p) && !noModels && !cli && <ModelsTable provider={p} list={list} />}

      <ConfirmDialog
        open={removing}
        onOpenChange={setRemoving}
        busy={removeBusy}
        title={t("providers.remove.title", { label: p.label })}
        body={p.key_hint ? t("providers.remove.body", { last4: p.key_hint }) : cli ? t("clis.remove.body", { cli: p.label }) : t("providers.remove.bodyLocal")}
        confirm={t("providers.remove.confirm")}
        onConfirm={() => void remove()}
      />
    </>
  );
}

/** Why a CLI is not usable and what the owner does about it (HUB-03): the app never logs in for Claude. */
function CliLoginHelp({ provider: p, testing }: { provider: Provider; testing: boolean }) {
  const t = useT();
  const core = useCore();
  const [login, setLogin] = useState<CliLoginStarted>();
  const [loginError, setLoginError] = useState<string>();
  const [starting, setStarting] = useState(false);
  if (testing || p.status === "connected") return null;
  const detail = p.status_detail;
  // Codex logs in through the app, on its own folder (Q10); Claude never does (HUB-03).
  const appLogin = p.vendor === "codex" && p.status !== "blocked";
  const text =
    detail === "cli_logged_out"
      ? t(p.vendor === "claude_code" ? "clis.login.claude" : appLogin ? "clis.login.codex" : "clis.login.other", { cli: p.label })
      : detail
        ? errorText(t, { code: detail, message_key: `errors.${detail}`, params: {} }, { vendor: p.label })
        : t(appLogin ? "clis.login.codex" : "clis.login.unknown", { cli: p.label });
  async function start() {
    setStarting(true);
    setLoginError(undefined);
    try {
      setLogin(await core.api.providerCliLoginStart({ provider_id: p.id }));
    } catch (e) {
      setLoginError(errorText(t, asApiError(e), { vendor: p.label }));
    } finally {
      setStarting(false);
    }
  }
  return (
    <Banner
      tone={p.status === "blocked" ? "danger" : "warning"}
      live={false}
      actions={
        <>
          {appLogin && !login && (
            <Button size="sm" variant="primary" loading={starting} onClick={() => void start()}>
              {t("clis.login.start", { cli: p.label })}
            </Button>
          )}
          <Button size="sm" onClick={() => void core.testProvider(p.id)}>
            {t("clis.login.check")}
          </Button>
        </>
      }
    >
      {text}
      {login && (
        <span className="mt-2 block">
          {t("clis.login.code")} <strong className="select-text font-mono text-base">{login.user_code}</strong>{" "}
          <ExternalLink href={login.verification_url}>{t("clis.login.open")}</ExternalLink>
        </span>
      )}
      {loginError && <span className="mt-2 block text-destructive">{loginError}</span>}
    </Banner>
  );
}

function priceCells(m: Model, local: boolean, t: ReturnType<typeof useT>, lang: "pt-BR" | "en") {
  if (local) return <td colSpan={2}>{t("providers.models.local")}</td>;
  if (!m.price)
    return (
      <td colSpan={2} className="text-muted">
        <span className="inline-flex items-center gap-1">
          <CircleHelp aria-hidden className="size-4" />
          {t("providers.models.noPrice")}
        </span>
      </td>
    );
  return (
    <>
      <td className="text-right">US$ {fmtPricePerM(m.price.input, lang)}</td>
      <td className="text-right">US$ {fmtPricePerM(m.price.output, lang)}</td>
    </>
  );
}

function ModelsTable({ provider: p, list }: { provider: Provider; list: ModelList | { code: string; message_key: string; params: Record<string, string> } | undefined }) {
  const t = useT();
  const { lang } = usePrefs();
  const core = useCore();
  const [filter, setFilter] = useState("");
  if (!list)
    return (
      <div className="flex flex-col gap-2">
        {Array.from({ length: 3 }, (_, i) => (
          <Skeleton key={i} className="h-5" />
        ))}
      </div>
    );
  if (!("models" in list))
    return (
      <Banner tone="danger" actions={<Button size="sm" onClick={() => void core.loadModels(p.id)}>{t("common.retry")}</Button>}>
        {t("providers.models.loadError")} {errorText(t, list, { vendor: vendorName(p.vendor, t) })}
      </Banner>
    );
  const vendor = vendorName(p.vendor, t);
  const q = filter.trim().toLowerCase();
  const shown = list.models.filter((m) => !q || m.label.toLowerCase().includes(q) || m.id.toLowerCase().includes(q));
  const local = p.kind === "local";
  return (
    <section className="flex flex-col gap-2">
      <div className="flex items-center justify-between gap-4">
        <h2 className="text-lg font-semibold">{t("providers.models.title", { count: list.models.length })}</h2>
        {list.models.length > 8 && (
          <Input aria-label={t("providers.models.filter")} placeholder={t("providers.models.filter")} value={filter} onChange={(e) => setFilter(e.target.value)} className="w-56" />
        )}
      </div>
      {list.models.length === 0 ? (
        <p className="text-muted">{local ? t("providers.local.noModels", { vendor }) : t("providers.models.empty", { vendor })}</p>
      ) : (
        <div className="overflow-x-auto">
          <table className="tabular w-full text-sm">
            <caption className="sr-only">{t("providers.models.caption", { label: p.label })}</caption>
            <thead className="text-left text-xs text-muted">
              <tr>
                <th scope="col" className="py-1 font-medium">{t("providers.models.col.model")}</th>
                <th scope="col" className="py-1 text-right font-medium">{t("providers.models.col.context")}</th>
                <th scope="col" className="py-1 text-right font-medium">{t("providers.models.col.input")}</th>
                <th scope="col" className="py-1 text-right font-medium">{t("providers.models.col.output")}</th>
              </tr>
            </thead>
            <tbody>
              {shown.map((m) => (
                <tr key={m.id} className="border-t border-border [&>td]:py-1.5">
                  <th scope="row" className="font-normal text-left">
                    {m.label}
                    {m.label !== m.id && <span className="block font-mono text-xs text-muted">{m.id}</span>}
                  </th>
                  <td className="text-right">{m.context_window ? fmtTokens(m.context_window, lang) : "—"}</td>
                  {priceCells(m, local, t, lang)}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {!local && list.prices_as_of && <p className="text-xs text-muted">{t("providers.models.priceNote", { date: fmtDate(list.prices_as_of, lang) })}</p>}
    </section>
  );
}
