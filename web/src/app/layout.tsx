import { createContext, useContext, useState, useSyncExternalStore, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { PanelLeft } from "lucide-react";
import { useCore } from "../core/core";
import { useT } from "../i18n";
import { useRoute } from "../lib/router";
import { Sheet } from "../components/ui/dialog";
import { IconButton } from "../components/ui/misc";
import { cn } from "../lib/utils";
import { SectionNav, sideOf } from "./nav";

export function useMedia(query: string) {
  return useSyncExternalStore(
    (cb) => {
      const m = matchMedia(query);
      m.addEventListener("change", cb);
      return () => m.removeEventListener("change", cb);
    },
    () => matchMedia(query).matches,
  );
}

/** Under this the column becomes a drawer (design §4.3). */
const WIDE = "(min-width: 1100px)";

/** The content panel (design M3 4.2): raised over the sunken column. */
export const panelClass = "my-2 mr-2 flex min-w-0 flex-1 flex-col overflow-hidden rounded-lg border border-border bg-background";

const ColumnCtx = createContext<{ slot: HTMLElement | null; from?: "left" | "right" }>({ slot: null });
const DrawerCtx = createContext<(() => void) | undefined>(undefined);

/**
 * The app's one side column (design M3 5.1): the list of the open section, and the sections under it.
 * It stays mounted between sections, so the navigation can move; each page puts its list in the slot.
 */
export function Column({ children }: { children: ReactNode }) {
  const wide = useMedia(WIDE);
  const { page } = useRoute();
  const [slot, setSlot] = useState<HTMLElement | null>(null);
  const [seen, setSeen] = useState<{ page: typeof page; from?: "left" | "right" }>({ page });
  if (seen.page !== page) setSeen({ page, from: sideOf(seen.page, page) });
  return (
    <ColumnCtx.Provider value={{ slot, from: seen.from }}>
      {wide && (
        <aside className="flex w-list shrink-0 flex-col overflow-hidden">
          <div ref={setSlot} className="flex min-h-0 flex-1 flex-col" />
          <SectionNav />
        </aside>
      )}
      {children}
    </ColumnCtx.Provider>
  );
}

/**
 * A section: its list in the column, its content in the panel. Under 1100 px the list and the
 * sections are in a left drawer that closes when an item is chosen (design §4.3).
 */
export function ListLayout({ list, listTitle, children }: { list: ReactNode; listTitle: string; children: ReactNode }) {
  const wide = useMedia(WIDE);
  const { slot, from } = useContext(ColumnCtx);
  const [open, setOpen] = useState(false);
  const closeOnPick = (e: React.MouseEvent) => {
    if ((e.target as Element).closest("a[href^='#'], [data-close-list]")) setOpen(false);
  };
  return (
    <DrawerCtx.Provider value={wide ? undefined : () => setOpen(true)}>
      {wide ? (
        slot &&
        createPortal(
          <div data-from={from} className="anim-column flex min-h-0 flex-1 flex-col">
            {list}
          </div>,
          slot,
        )
      ) : (
        <Sheet open={open} onOpenChange={setOpen} title={listTitle}>
          <div className="flex min-h-0 flex-1 flex-col" onClickCapture={closeOnPick}>
            <div className="flex min-h-0 flex-1 flex-col">{list}</div>
            <SectionNav />
          </div>
        </Sheet>
      )}
      <div className={cn(panelClass, !wide && "ml-2")}>{children}</div>
    </DrawerCtx.Provider>
  );
}

/** Opens the drawer; only there when the column is one. Carries the pending approvals, which the drawer hides. */
function DrawerToggle() {
  const t = useT();
  const open = useContext(DrawerCtx);
  const pending = useCore().pending.length;
  if (!open) return null;
  return (
    <IconButton label={pending ? t("nav.menu.pending", { count: pending }) : t("nav.menu")} onClick={open} className="relative">
      <PanelLeft aria-hidden />
      {pending > 0 && (
        <span aria-hidden className="tabular absolute -right-1 -top-1 flex h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1 text-xs leading-none text-primary-foreground">
          {pending}
        </span>
      )}
    </IconButton>
  );
}

/** 48 px content header (design §4.1). */
export function ContentHeader({ children }: { children?: ReactNode }) {
  return (
    <header className="flex h-12 shrink-0 items-center gap-2 border-b border-border px-4">
      <DrawerToggle />
      {children}
    </header>
  );
}

/** Title row of a list in the column, with its action. */
export function ListHeader({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <div className="flex h-12 shrink-0 items-center justify-between border-b border-border px-4">
      <h2 className="font-semibold">{title}</h2>
      {children}
    </div>
  );
}
