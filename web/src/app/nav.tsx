import { Blocks, Coins, MessagesSquare, PlugZap, Settings, SquareUser } from "lucide-react";
import { useCore } from "../core/core";
import { useT } from "../i18n";
import { useRoute, type Route } from "../lib/router";
import { cn } from "../lib/utils";
import { Hint } from "../components/ui/misc";

type Page = Route["page"];
const SECTIONS: { page: Page; icon: typeof Settings }[] = [
  { page: "chat", icon: MessagesSquare },
  { page: "agents", icon: SquareUser },
  { page: "providers", icon: PlugZap },
  { page: "mcp", icon: Blocks },
  { page: "costs", icon: Coins },
  { page: "settings", icon: Settings },
];

/** Which side the list of `to` comes from, seen from `from`: the order of the pills. */
export function sideOf(from: Page, to: Page): "left" | "right" {
  const at = (p: Page) => SECTIONS.findIndex((s) => s.page === p);
  return at(to) > at(from) ? "right" : "left";
}

/**
 * The app's sections, under the list (design M3 5.1): icons, and the open one grows to show its name.
 * The name is in every link, only out of sight in the others (no aria-label to disagree with it, WCAG 2.5.3).
 */
export function SectionNav({ onLeave }: { onLeave?: () => void }) {
  const t = useT();
  const { page: current } = useRoute();
  const pending = useCore().pending.length;
  return (
    <nav aria-label={t("nav.main")} data-region className="m-2 shrink-0 rounded-lg border border-border bg-surface p-1">
      <ul className="flex gap-0.5">
        {SECTIONS.map(({ page, icon: Icon }) => {
          const active = page === current;
          const badge = page === "chat" && pending > 0;
          return (
            <li key={page} className={cn("section-pill min-w-0 basis-7", active ? "grow" : "grow-0")}>
              <Hint text={t(`nav.${page}`)}>
                <a
                  href={`#/${page}`}
                  aria-current={active ? "page" : undefined}
                  onClick={active ? undefined : onLeave}
                  className={cn(
                    "flex h-(--control-h) items-center justify-center rounded-md transition-colors",
                    active ? "bg-primary text-primary-foreground" : "text-muted hover:bg-sunken hover:text-foreground",
                  )}
                >
                  <span className="relative shrink-0">
                    <Icon aria-hidden className="size-4.5" />
                    {/* Pending approvals (design 4.1): a number on the icon; the name says it in words. */}
                    {badge && (
                      <span
                        aria-hidden
                        className={cn(
                          "tabular absolute -right-2 -top-2 flex h-4 min-w-4 items-center justify-center rounded-full px-1 text-xs leading-none",
                          active ? "bg-primary-foreground text-primary" : "bg-primary text-primary-foreground",
                        )}
                      >
                        {pending}
                      </span>
                    )}
                  </span>
                  <span
                    aria-hidden={badge || undefined}
                    className={cn("section-name truncate text-sm font-semibold", active ? "max-w-28" : "max-w-0 opacity-0", active && (badge ? "ml-3" : "ml-1.5"))}
                  >
                    {t(`nav.${page}`)}
                  </span>
                  {badge && <span className="sr-only">{t("nav.chat.pending", { count: pending })}</span>}
                </a>
              </Hint>
            </li>
          );
        })}
      </ul>
    </nav>
  );
}
