import { useCallback, useRef, type ComponentProps, type ReactNode } from "react";
import * as Tip from "@radix-ui/react-tooltip";
import { CircleCheck, CircleSlash, Info, LoaderCircle, TriangleAlert, X } from "lucide-react";
import { cn } from "../../lib/utils";
import { useT } from "../../i18n";
import { Button } from "./button";

/** Design §12 `Skeleton`: no shimmer (§10). */
export function Skeleton({ className }: { className?: string }) {
  return <div aria-hidden className={cn("rounded-md bg-border/70", className)} />;
}

/** Design §12 `Badge`, neutral (e.g. "local"). */
export function Badge({ className, ...props }: ComponentProps<"span">) {
  return <span className={cn("rounded-sm border border-border px-1 text-xs text-muted", className)} {...props} />;
}

export type Status = "ok" | "stopped" | "error" | "busy";
const statusIcon = { ok: CircleCheck, stopped: CircleSlash, error: TriangleAlert, busy: LoaderCircle };
const statusColor = { ok: "text-success", stopped: "text-muted", error: "text-destructive", busy: "text-muted" };

/** Design §12 `StatusLabel`: icon and text always, never color alone. `hideText` keeps the text for screen readers. */
export function StatusLabel({ status, text, hideText }: { status: Status; text: string; hideText?: boolean }) {
  const Icon = statusIcon[status];
  return (
    <span className="inline-flex items-center gap-1 text-sm">
      <Icon aria-hidden className={cn("size-4 shrink-0", statusColor[status], status === "busy" && "spin")} />
      <span className={hideText ? "sr-only" : undefined}>{text}</span>
    </span>
  );
}

const tone = {
  info: "bg-accent-soft",
  success: "bg-success-soft",
  warning: "bg-warning-soft",
  danger: "bg-danger-soft",
};
const toneIcon = { info: Info, success: CircleCheck, warning: TriangleAlert, danger: TriangleAlert };
const toneIconColor = { info: "text-primary", success: "text-success", warning: "text-warning", danger: "text-destructive" };

/**
 * Design §12 `Banner`. `role` follows the tone: `alert` for danger, `status` otherwise,
 * unless the banner is static content (`live={false}`).
 */
export function Banner({
  tone: kind,
  children,
  actions,
  onDismiss,
  live = true,
  className,
}: {
  tone: keyof typeof tone;
  children: ReactNode;
  actions?: ReactNode;
  onDismiss?: () => void;
  live?: boolean;
  className?: string;
}) {
  const t = useT();
  const Icon = toneIcon[kind];
  return (
    <div
      role={live ? (kind === "danger" ? "alert" : "status") : undefined}
      className={cn("flex items-start gap-2 rounded-md px-3 py-2", tone[kind], className)}
    >
      <Icon aria-hidden className={cn("mt-0.5 size-4 shrink-0", toneIconColor[kind])} />
      <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-2">
        <div className="min-w-0 flex-1 basis-60">{children}</div>
        {actions && <div className="flex flex-wrap gap-2">{actions}</div>}
      </div>
      {onDismiss && (
        <Button variant="ghost" size="icon" aria-label={t("common.dismiss")} onClick={onDismiss} className="-my-1 -mr-2">
          <X aria-hidden />
        </Button>
      )}
    </div>
  );
}

/** Icon-only button: always an `aria-label`, plus a tooltip after 500 ms (design §12). */
export function IconButton({ label, children, ...props }: ComponentProps<typeof Button> & { label: string }) {
  return (
    <Tip.Root delayDuration={500}>
      <Tip.Trigger asChild>
        <Button variant="ghost" size="icon" aria-label={label} {...props}>
          {children}
        </Button>
      </Tip.Trigger>
      <Tip.Portal>
        <Tip.Content
          sideOffset={4}
          className="anim-pop z-50 rounded-md bg-foreground px-2 py-1 text-xs text-background shadow-overlay"
        >
          {label}
        </Tip.Content>
      </Tip.Portal>
    </Tip.Root>
  );
}

export const TooltipProvider = Tip.Provider;

/** Text tooltip on any element (e.g. "?" next to a cost). The text is also in the DOM for readers. */
export function Hint({ text, children }: { text: string; children: ReactNode }) {
  return (
    <Tip.Root delayDuration={500}>
      <Tip.Trigger asChild>{children}</Tip.Trigger>
      <Tip.Portal>
        <Tip.Content sideOffset={4} className="anim-pop z-50 max-w-xs rounded-md bg-foreground px-2 py-1 text-xs text-background">
          {text}
        </Tip.Content>
      </Tip.Portal>
    </Tip.Root>
  );
}

export const popoverClass = "anim-pop z-50 rounded-lg bg-surface p-1 shadow-overlay";
export const menuItemClass =
  "flex cursor-default select-none items-center gap-2 rounded-sm px-2 py-1.5 text-base outline-none data-[disabled]:opacity-50 data-[highlighted]:bg-sunken";

/**
 * One polite live region that stays mounted (a remounted node is often not read). The text is
 * cleared and written again, so the same message twice is announced twice.
 */
export function useAnnouncer() {
  const ref = useRef<HTMLDivElement>(null);
  const announce = useCallback((text: string) => {
    if (ref.current) ref.current.textContent = "";
    setTimeout(() => {
      if (ref.current) ref.current.textContent = text;
    }, 50);
  }, []);
  return [ref, announce] as const;
}
