import "../../i18n/studio";
import { useT } from "../../i18n";
import { arrowNav } from "../../lib/keys";
import { routePath, type Route } from "../../lib/router";
import { cn } from "../../lib/utils";
import { ListHeader } from "../../app/layout";

export type Section = Extract<Route, { page: "settings" }>["section"];
export const sectionTitle = (s: Section) => (s ? (`settings.${s}.title` as const) : "settings.appearance");
const SECTIONS: Section[] = [undefined, "models", "audit"];

/** The sections of Configurações, in the column (design M3 5.1). */
export function SettingsList({ active }: { active: Section }) {
  const t = useT();
  return (
    <nav aria-label={t("settings.title")} data-region className="flex min-h-0 flex-1 flex-col">
      <ListHeader title={t("settings.title")} />
      <ul className="flex-1 overflow-y-auto p-2" onKeyDown={arrowNav}>
        {SECTIONS.map((section) => (
          <li key={section ?? ""}>
            <a
              data-item
              href={`#${routePath({ page: "settings", section })}`}
              aria-current={section === active ? "page" : undefined}
              tabIndex={section === active ? 0 : -1}
              className={cn("block rounded-md px-2 py-1.5 hover:bg-background", section === active && "bg-accent-soft hover:bg-accent-soft")}
            >
              {t(sectionTitle(section))}
            </a>
          </li>
        ))}
      </ul>
    </nav>
  );
}
