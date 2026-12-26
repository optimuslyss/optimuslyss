import "../../i18n/studio";
import { useEffect, useState } from "react";
import type { ModelRef, Settings } from "../../api/bindings";
import { asApiError, useCore } from "../../core/core";
import { errorText, useT } from "../../i18n";
import { fmtDate } from "../../lib/format";
import { setPrefs, usePrefs, type Lang, type Theme } from "../../lib/prefs";
import { ContentHeader } from "../../app/layout";
import { useShell, useTitle } from "../../app/shell-context";
import { Button } from "../../components/ui/button";
import { inputClass } from "../../components/ui/field";
import { Banner, useAnnouncer } from "../../components/ui/misc";
import { ModelPicker } from "../chat/ModelPicker";

const THEMES: Theme[] = ["system", "light", "dark"];

/**
 * Design §5.8, cut to what M1 has (plan D4, D5, D15): theme and language in localStorage,
 * USD only, catalog shown read-only (no download in M1).
 */
export function SettingsPage() {
  const t = useT();
  const prefs = usePrefs();
  const core = useCore();
  const shell = useShell();
  const [statusRef, announce] = useAnnouncer();
  useTitle(t("settings.title"));

  const save = (patch: Parameters<typeof setPrefs>[0]) => {
    setPrefs(patch);
    announce(t("settings.saved"));
  };

  // Instance settings the core keeps (M2 5.13): the utility model that summarises long chats.
  const [instance, setInstance] = useState<Settings>();
  const [instanceError, setInstanceError] = useState<ReturnType<typeof asApiError>>();
  const [pickerOpen, setPickerOpen] = useState(false);
  useEffect(() => {
    core.api.settingsGet({}).then(setInstance, (e) => setInstanceError(asApiError(e)));
  }, [core.api]);
  async function utility(model: ModelRef | null) {
    if (!instance) return;
    try {
      setInstance(await core.api.settingsUpdate({ ...instance, utility_model: model }));
      announce(t("settings.utility.saved"));
    } catch (e) {
      setInstanceError(asApiError(e));
    }
  }

  async function slots(n: number) {
    if (!instance) return;
    try {
      setInstance(await core.api.settingsUpdate({ ...instance, cli_slots: n }));
      announce(t("settings.saved"));
    } catch (e) {
      setInstanceError(asApiError(e));
    }
  }

  return (
    <div className="flex min-w-0 flex-1 flex-col">
      <ContentHeader>
        <h1 className="font-semibold">{t("settings.title")}</h1>
      </ContentHeader>
      <main id="main" tabIndex={-1} data-region className="flex-1 overflow-y-auto p-6">
        <form className="mx-auto flex max-w-xl flex-col gap-8" onSubmit={(e) => e.preventDefault()}>
          <section className="flex flex-col gap-2">
            <h2 className="text-lg font-semibold">{t("settings.appearance")}</h2>
            <fieldset className="flex flex-col gap-1">
              <legend className="mb-1 text-sm font-medium">{t("settings.theme")}</legend>
              {THEMES.map((th) => (
                <label key={th} className="flex items-center gap-2">
                  <input type="radio" name="theme" value={th} checked={prefs.theme === th} onChange={() => save({ theme: th })} className="size-4 accent-primary" />
                  {t(`settings.theme.${th}`)}
                </label>
              ))}
            </fieldset>
          </section>

          <section className="flex flex-col gap-2">
            <h2 className="text-lg font-semibold">
              <label htmlFor="lang">{t("settings.language")}</label>
            </h2>
            <select id="lang" className={`${inputClass} w-64`} value={prefs.lang} onChange={(e) => save({ lang: e.target.value as Lang })}>
              <option value="pt-BR" lang="pt-BR">
                Português (Brasil)
              </option>
              <option value="en" lang="en">
                English
              </option>
            </select>
          </section>

          <section className="flex flex-col items-start gap-2">
            <h2 className="text-lg font-semibold">{t("settings.utility.title")}</h2>
            <p className="text-sm text-muted">{t("settings.utility.hint")}</p>
            {instanceError && <Banner tone="danger">{errorText(t, instanceError)}</Banner>}
            {instance && (
              <div className="flex flex-wrap items-center gap-2">
                <ModelPicker value={instance.utility_model} onChange={(m) => void utility(m)} open={pickerOpen} onOpenChange={setPickerOpen} side="bottom" noCli />
                {instance.utility_model && (
                  <Button size="sm" variant="ghost" onClick={() => void utility(null)}>
                    {t("settings.utility.clear")}
                  </Button>
                )}
              </div>
            )}
          </section>

          {instance && (
            <section className="flex flex-col items-start gap-2">
              <h2 className="text-lg font-semibold">
                <label htmlFor="cli-slots">{t("settings.cliSlots.label")}</label>
              </h2>
              <p id="cli-slots-hint" className="text-sm text-muted">{t("settings.cliSlots.hint")}</p>
              <select id="cli-slots" aria-describedby="cli-slots-hint" className={`${inputClass} w-24`} value={instance.cli_slots} onChange={(e) => void slots(Number(e.target.value))}>
                {[1, 2, 3, 4, 5, 6, 7, 8].map((n) => (
                  <option key={n} value={n}>
                    {n}
                  </option>
                ))}
              </select>
            </section>
          )}

          <section className="flex flex-col items-start gap-2">
            <h2 className="text-lg font-semibold">{t("settings.audit.title")}</h2>
            <a href="#/settings/audit" className="text-primary underline underline-offset-2">
              {t("settings.audit.open")}
            </a>
          </section>

          <section className="flex flex-col gap-2">
            <h2 className="text-lg font-semibold">{t("settings.currency")}</h2>
            <p className="text-muted">{t("settings.currency.usdOnly")}</p>
          </section>

          <section className="flex flex-col gap-2">
            <h2 className="text-lg font-semibold">{t("settings.catalog")}</h2>
            {core.catalog && (
              <p>
                {t("settings.catalog.status", { version: core.catalog.version, date: fmtDate(core.catalog.prices_as_of, prefs.lang) })}{" "}
                {core.catalog.source === "embedded" && <span className="text-muted">{t("settings.catalog.embedded")}</span>}
              </p>
            )}
          </section>

          <section className="flex flex-col items-start gap-2">
            <h2 className="text-lg font-semibold">{t("settings.shortcuts")}</h2>
            <Button onClick={shell.openShortcuts}>{t("shortcuts.title")}</Button>
          </section>

          <div ref={statusRef} role="status" className="sr-only" />
        </form>
      </main>
    </div>
  );
}
