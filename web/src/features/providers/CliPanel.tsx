import { useCallback, useEffect, useState } from "react";
import type { CliDetection } from "../../api/bindings";
import { asApiError, useCore } from "../../core/core";
import { errorText, useT, type MessageKey } from "../../i18n";
import { fmtDate } from "../../lib/format";
import { usePrefs } from "../../lib/prefs";
import { navigate } from "../../lib/router";
import { Button } from "../../components/ui/button";
import { ConfirmDialog } from "../../components/ui/dialog";
import { Badge, Banner, Skeleton } from "../../components/ui/misc";
import { ExternalLink } from "../../components/external-link";

/**
 * The agent CLIs of the catalog (HUB-03, m3-plano §4): found or not, with the
 * vendor's terms shown before connecting. The app never installs a CLI and
 * never starts the Claude login.
 */
export function CliPanel() {
  const t = useT();
  const { api, reloadProviders } = useCore();
  const [clis, setClis] = useState<CliDetection[]>();
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [connecting, setConnecting] = useState<CliDetection>();

  const detect = useCallback(async () => {
    setBusy(true);
    setError(undefined);
    try {
      setClis((await api.providerDetectClis({})).clis);
    } catch (e) {
      setError(errorText(t, asApiError(e)));
    } finally {
      setBusy(false);
    }
  }, [api, t]);

  useEffect(() => {
    const timer = setTimeout(() => void detect(), 0);
    return () => clearTimeout(timer);
  }, [detect]);

  async function connect(c: CliDetection) {
    if (!c.terms) return;
    setBusy(true);
    try {
      const p = await api.providerCliConnect({ vendor: c.vendor, terms_read_at: c.terms.read_at });
      setConnecting(undefined);
      await reloadProviders();
      navigate({ page: "providers", id: p.id });
    } catch (e) {
      setConnecting(undefined);
      setError(errorText(t, asApiError(e), { vendor: c.label }));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="flex flex-col gap-4" aria-busy={busy || undefined}>
      <div className="flex items-center justify-between gap-4">
        <h1 className="text-xl font-semibold">{t("clis.title")}</h1>
        <Button loading={busy} onClick={() => void detect()}>
          {t("clis.detect")}
        </Button>
      </div>
      <p className="text-muted">{t("clis.intro")}</p>
      {error && (
        <Banner tone="danger" onDismiss={() => setError(undefined)}>
          {error}
        </Banner>
      )}
      {!clis ? (
        <div className="flex flex-col gap-2">
          {Array.from({ length: 4 }, (_, i) => (
            <Skeleton key={i} className="h-16" />
          ))}
        </div>
      ) : (
        <ul className="flex flex-col gap-2">
          {clis.map((c) => (
            <CliRow key={c.vendor} cli={c} onConnect={() => setConnecting(c)} />
          ))}
        </ul>
      )}
      <ConfirmDialog
        open={!!connecting}
        onOpenChange={(o) => !o && setConnecting(undefined)}
        busy={busy}
        confirmVariant="secondary"
        title={t("clis.terms.title", { cli: connecting?.label ?? "" })}
        body={connecting?.terms ? <TermsText cli={connecting} /> : null}
        confirm={t("clis.terms.confirm")}
        onConfirm={() => connecting && void connect(connecting)}
      />
    </section>
  );
}

function TermsText({ cli }: { cli: CliDetection }) {
  const t = useT();
  const { lang } = usePrefs();
  const terms = cli.terms;
  if (!terms) return null;
  return (
    <>
      {t(terms.summary_key as MessageKey)}{" "}
      {t("clis.terms.readAt", { date: fmtDate(terms.read_at, lang) })}{" "}
      <ExternalLink href={terms.source}>{t("clis.terms.source")}</ExternalLink>
      <br />
      <strong>{t("clis.terms.risk")}</strong>
    </>
  );
}

function CliRow({ cli: c, onConnect }: { cli: CliDetection; onConnect: () => void }) {
  const t = useT();
  const desktop = c.terms?.cases.find((x) => x.case === "desktop_interactive")?.state;
  const blockedTerms = !c.terms || desktop === "blocked";
  const badBinary = c.found?.integrity === "mismatch" || c.found?.integrity === "blocked_version";
  const partial = c.isolation.level !== "full";
  return (
    <li className="flex flex-wrap items-center justify-between gap-3 rounded-md border border-border p-3">
      <div className="flex min-w-0 flex-col gap-1">
        <div className="flex flex-wrap items-center gap-2">
          <span className="font-medium">{c.label}</span>
          {c.found ? (
            <span className="font-mono text-xs text-muted">{c.found.version ?? t("clis.noVersion")}</span>
          ) : (
            <Badge>{t("clis.notFound")}</Badge>
          )}
          {c.found && <Badge>{t(`clis.integrity.${c.found.integrity}` as MessageKey)}</Badge>}
          {c.found && partial && <Badge>{t("clis.isolation.partial")}</Badge>}
          {c.provider && <Badge>{t("clis.connected")}</Badge>}
        </div>
        {!c.found && (
          <span className="text-sm text-muted">
            {t("clis.install", { cli: c.label })} <ExternalLink href={c.install_url}>{t("clis.installLink")}</ExternalLink>
          </span>
        )}
        {badBinary && <span className="text-sm text-destructive">{t(`errors.${c.found?.integrity === "mismatch" ? "cli_modified" : "cli_blocked"}` as MessageKey, { min: c.min_version })}</span>}
        {c.found && partial && c.gaps.length > 0 && (
          <span className="text-xs text-muted">{c.gaps.map((g) => t(`clis.gap.${g}` as MessageKey)).join(" · ")}</span>
        )}
      </div>
      {c.provider ? (
        <Button onClick={() => c.provider && navigate({ page: "providers", id: c.provider.id })}>{t("clis.open")}</Button>
      ) : (
        <Button variant="primary" disabled={!c.found || badBinary || blockedTerms} onClick={onConnect}>
          {t("clis.connect")}
        </Button>
      )}
    </li>
  );
}
