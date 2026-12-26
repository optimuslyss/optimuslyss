import { useT } from "../../i18n";
import { usePrefs, type Prefs, type Theme } from "../../lib/prefs";
import { DARK_THEMES, LIGHT_THEMES } from "../../lib/themes";
import { cn } from "../../lib/utils";

const MODES: Theme[] = ["system", "light", "dark"];

/** Settings → Aparência (design M3 4.1): the mode, and the palette of each side. */
export function ThemePicker({ save }: { save: (patch: Partial<Prefs>) => void }) {
  const t = useT();
  const prefs = usePrefs();
  return (
    <div className="flex flex-col gap-5">
      <fieldset>
        <legend className="mb-2 text-sm font-medium">{t("settings.theme")}</legend>
        <div className="inline-flex rounded-lg border border-border bg-sunken p-0.5">
          {MODES.map((mode) => (
            <label
              key={mode}
              className="flex h-control cursor-pointer items-center rounded-md px-4 text-muted has-[:checked]:bg-surface has-[:checked]:font-medium has-[:checked]:text-foreground has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-offset-2 has-[:focus-visible]:outline-ring"
            >
              <input type="radio" name="theme" value={mode} checked={prefs.theme === mode} onChange={() => save({ theme: mode })} className="sr-only" />
              {t(`settings.theme.${mode}`)}
            </label>
          ))}
        </div>
      </fieldset>
      <Palettes legend={t("settings.theme.lightPalette")} name="light-theme" options={LIGHT_THEMES} value={prefs.lightTheme} onChange={(lightTheme) => save({ lightTheme })} />
      <Palettes legend={t("settings.theme.darkPalette")} name="dark-theme" options={DARK_THEMES} value={prefs.darkTheme} onChange={(darkTheme) => save({ darkTheme })} />
    </div>
  );
}

function Palettes<Id extends string>({
  legend,
  name,
  options,
  value,
  onChange,
}: {
  legend: string;
  name: string;
  options: readonly { id: Id; pt: string; en: string }[];
  value: Id;
  onChange: (id: Id) => void;
}) {
  const { lang } = usePrefs();
  return (
    <fieldset>
      <legend className="mb-2 text-sm font-medium">{legend}</legend>
      <div className="flex flex-wrap gap-3">
        {options.map((o) => (
          <label
            key={o.id}
            className="flex w-40 cursor-pointer flex-col gap-1.5 rounded-lg text-sm has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-offset-2 has-[:focus-visible]:outline-ring"
          >
            <Miniature theme={o.id} selected={o.id === value} />
            <span className="flex items-center gap-2">
              <input type="radio" name={name} value={o.id} checked={o.id === value} onChange={() => onChange(o.id)} className="size-4 accent-primary outline-none" />
              {lang === "en" ? o.en : o.pt}
            </span>
          </label>
        ))}
      </div>
    </fieldset>
  );
}

/** The app in miniature, painted with the theme's own tokens (`data-theme` works on any element). */
function Miniature({ theme, selected }: { theme: string; selected: boolean }) {
  return (
    <span aria-hidden className={cn("block rounded-lg border-2 p-0.5", selected ? "border-primary" : "border-transparent")}>
      <span data-theme={theme} className="flex h-24 overflow-hidden rounded-md border border-border bg-sunken">
        <span className="flex w-10 shrink-0 flex-col gap-1.5 px-1.5 py-2">
          <span className="h-1.5 w-5 rounded-full bg-foreground" />
          <span className="h-3 rounded-sm bg-accent-soft" />
          <span className="h-1 w-6 rounded-full bg-muted opacity-60" />
          <span className="h-1 w-4 rounded-full bg-muted opacity-60" />
        </span>
        <span className="my-1 mr-1 flex flex-1 flex-col gap-1.5 rounded-sm border border-border bg-background p-2">
          <span className="h-2.5 w-10 self-end rounded-md border border-border bg-surface" />
          <span className="h-1 w-full rounded-full bg-foreground opacity-80" />
          <span className="h-1 w-3/4 rounded-full bg-muted" />
          <span className="mt-auto flex h-4 items-center justify-end rounded-md border border-border-strong bg-surface px-1">
            <span className="size-2 rounded-full bg-primary" />
          </span>
        </span>
      </span>
    </span>
  );
}
