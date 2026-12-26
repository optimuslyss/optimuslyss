import type { ReactNode } from "react";
import { cn } from "../../lib/utils";

/** One choice among a few, side by side: a radio group that looks like one control. */
export function Segmented<T extends string>({
  label,
  name,
  options,
  value,
  onChange,
  hideLabel,
  fill,
}: {
  label: string;
  name: string;
  options: { id: T; label: string; extra?: ReactNode; disabled?: boolean }[];
  value: T;
  onChange: (id: T) => void;
  hideLabel?: boolean;
  /** Takes the whole width. */
  fill?: boolean;
}) {
  return (
    <fieldset className={cn("min-w-0", fill && "w-full")}>
      <legend className={hideLabel ? "sr-only" : "mb-2 text-sm font-medium"}>{label}</legend>
      <div className={cn("rounded-lg border border-border bg-sunken p-0.5", fill ? "flex" : "inline-flex flex-wrap")}>
        {options.map((o) => (
          <label
            key={o.id}
            className={cn(
              "flex h-control-sm cursor-pointer items-center justify-center gap-1.5 rounded-md px-3 text-muted has-[:checked]:bg-surface has-[:checked]:font-medium has-[:checked]:text-foreground has-[:disabled]:cursor-default has-[:disabled]:opacity-50 has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-offset-2 has-[:focus-visible]:outline-ring",
              fill && "flex-1",
            )}
          >
            <input type="radio" name={name} value={o.id} checked={o.id === value} disabled={o.disabled} onChange={() => onChange(o.id)} className="sr-only" />
            {o.label}
            {o.extra}
          </label>
        ))}
      </div>
    </fieldset>
  );
}
