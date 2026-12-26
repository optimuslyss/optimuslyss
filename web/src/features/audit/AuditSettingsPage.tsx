import "../../i18n/studio";
import { useCallback, useEffect, useId, useState } from "react";
import type { Settings } from "../../api/bindings";
import { asApiError, useCore } from "../../core/core";
import { errorText, useT } from "../../i18n";
import { navigate } from "../../lib/router";
import { inputClass } from "../../components/ui/field";
import { cn } from "../../lib/utils";
import { Banner, useAnnouncer } from "../../components/ui/misc";
import { AuditView } from "./AuditView";

const RETENTION = [30, 90, 180, 365];

/** Settings → Auditoria (design 5.13): the whole `AuditView` for every agent, and the retention. */
export function AuditSettings({ q }: { q?: string }) {
  const t = useT();
  const core = useCore();
  const [settings, setSettings] = useState<Settings>();
  const [error, setError] = useState<ReturnType<typeof asApiError>>();
  const [statusRef, announce] = useAnnouncer();
  const retentionId = useId();

  useEffect(() => {
    core.api.settingsGet({}).then(setSettings, (e) => setError(asApiError(e)));
  }, [core.api]);

  const onQuery = useCallback((next: string | undefined) => navigate({ page: "settings", section: "audit", q: next }, true), []);

  async function retention(days: number) {
    if (!settings) return;
    try {
      setSettings(await core.api.settingsUpdate({ ...settings, audit_retention_days: days }));
      announce(t("settings.audit.saved"));
    } catch (e) {
      setError(asApiError(e));
    }
  }

  return (
    <div className="mx-auto flex max-w-5xl flex-col gap-6">
      {error && <Banner tone="danger">{errorText(t, error)}</Banner>}
      {settings && (
        <div className="flex items-center gap-2">
          <label htmlFor={retentionId} className="text-sm font-medium">
            {t("settings.audit.retention")}
          </label>
          <select id={retentionId} value={settings.audit_retention_days} onChange={(e) => void retention(Number(e.target.value))} className={cn(inputClass, "w-40")}>
            {RETENTION.map((d) => (
              <option key={d} value={d}>
                {t("settings.audit.days", { count: d })}
              </option>
            ))}
          </select>
        </div>
      )}
      <AuditView q={q} onQuery={onQuery} />
      <div ref={statusRef} role="status" className="sr-only" />
    </div>
  );
}
