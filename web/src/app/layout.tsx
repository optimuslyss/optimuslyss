import { createContext, useContext, useState, useSyncExternalStore, type ReactNode } from "react";
import { PanelLeft } from "lucide-react";
import { Sheet } from "../components/ui/dialog";
import { IconButton } from "../components/ui/misc";
import { cn } from "../lib/utils";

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

/** The content panel (design M3 4.2): raised over the sunken rail and list. */
export const panelClass = "my-2 mr-2 flex min-w-0 flex-1 flex-col overflow-hidden rounded-lg border border-border bg-background";

const ListCtx = createContext<{ wide: boolean; open: () => void }>({ wide: true, open() {} });

/**
 * Content area with the 280 px list column (Conversas, Provedores). Under 1100 px the list
 * becomes a left drawer that closes when an item is chosen (design §4.3).
 */
export function ListLayout({ list, listTitle, children }: { list: ReactNode; listTitle: string; children: ReactNode }) {
  const wide = useMedia("(min-width: 1100px)");
  const [open, setOpen] = useState(false);
  const closeOnPick = (e: React.MouseEvent) => {
    if ((e.target as Element).closest("a[href^='#'], [data-close-list]")) setOpen(false);
  };
  return (
    <ListCtx.Provider value={{ wide, open: () => setOpen(true) }}>
      {wide ? (
        <aside className="flex w-list shrink-0 flex-col">{list}</aside>
      ) : (
        <Sheet open={open} onOpenChange={setOpen} title={listTitle}>
          <div className="flex min-h-0 flex-1 flex-col" onClickCapture={closeOnPick}>
            {list}
          </div>
        </Sheet>
      )}
      <div className={cn(panelClass, !wide && "ml-2")}>{children}</div>
    </ListCtx.Provider>
  );
}

/** "Mostrar conversas" button of the content header, only when the list is a drawer. */
export function ListToggle({ label }: { label: string }) {
  const { wide, open } = useContext(ListCtx);
  if (wide) return null;
  return (
    <IconButton label={label} onClick={open}>
      <PanelLeft aria-hidden />
    </IconButton>
  );
}

/** 48 px content header (design §4.1). */
export function ContentHeader({ children }: { children: ReactNode }) {
  return <header className="flex h-12 shrink-0 items-center gap-2 border-b border-border px-4">{children}</header>;
}
