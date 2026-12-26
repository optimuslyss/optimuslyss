import { createContext, useContext, useEffect, useRef, useState, useSyncExternalStore, type ReactNode, type RefObject } from "react";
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

type Side = "left" | "right";
/** `leftRef`: a section was chosen in the drawer, which goes away with its page; the next page takes the focus. */
const ColumnCtx = createContext<{ wide: boolean; slot: HTMLElement | null; from?: Side; leftRef: RefObject<boolean> }>({ wide: true, slot: null, leftRef: { current: false } });
const DrawerCtx = createContext<(() => void) | undefined>(undefined);

/**
 * The app's one side column (design M3 5.1): the list of the open section, and the sections under it.
 * It stays mounted between sections, so the navigation can move; each page puts its list in the slot.
 */
export function Column({ children }: { children: ReactNode }) {
  const wide = useMedia(WIDE);
  const { page } = useRoute();
  const [slot, setSlot] = useState<HTMLElement | null>(null);
  const [seen, setSeen] = useState<{ page: typeof page; from?: Side }>({ page });
  const leftRef = useRef(false);
  if (seen.page !== page) setSeen({ page, from: sideOf(seen.page, page) });
  return (
    <ColumnCtx.Provider value={{ wide, slot, from: seen.from, leftRef }}>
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
  const { wide, slot, from, leftRef } = useContext(ColumnCtx);
  // Once in, the list stays put: the column coming back from a drawer is not a change of section.
  const [side, setSide] = useState(from);
  const [open, setOpen] = useState(false);
  // On capture: closing takes the link away before its own onClick would run.
  const closeOnPick = (e: React.MouseEvent) => {
    const picked = (e.target as Element).closest("a[href^='#'], [data-close-list]");
    if (!picked) return;
    leftRef.current = picked.matches("[data-section]:not([aria-current])");
    setOpen(false);
  };
  return (
    <DrawerCtx.Provider value={wide ? undefined : () => setOpen(true)}>
      {wide ? (
        slot &&
        createPortal(
          <div data-from={side} onAnimationEnd={() => setSide(undefined)} className="anim-column flex min-h-0 flex-1 flex-col">
            {list}
          </div>,
          slot,
        )
      ) : (
        <Sheet open={open} onOpenChange={setOpen} title={listTitle}>
          <div className="flex min-h-0 flex-1 flex-col" onClickCapture={closeOnPick}>
            {list}
            <SectionNav />
          </div>
        </Sheet>
      )}
      <div className={cn(panelClass, !wide && "ml-2")}>{children}</div>
    </DrawerCtx.Provider>
  );
}

/** Opens the drawer; only there when the column is one. Carries the pending approvals, which the drawer hides. */
export function DrawerToggle() {
  const t = useT();
  const open = useContext(DrawerCtx);
  const { leftRef } = useContext(ColumnCtx);
  const pending = useCore().pending.length;
  const ref = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!leftRef.current || !ref.current) return;
    leftRef.current = false;
    ref.current.focus();
  }, [leftRef]);
  if (!open) return null;
  return (
    <IconButton ref={ref} label={pending ? t("nav.menu.pending", { count: pending }) : t("nav.menu")} onClick={open} className="relative">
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
  // With the column in a drawer, this is where F6 finds the way to it.
  const drawer = useContext(DrawerCtx);
  return (
    <header data-region={drawer && ""} className="flex h-12 shrink-0 items-center gap-2 border-b border-border px-4">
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
