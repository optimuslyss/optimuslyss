import * as Pop from "@radix-ui/react-popover";
import * as Menu from "@radix-ui/react-dropdown-menu";
import { Command } from "cmdk";
import { Check, ChevronDown, Plus } from "lucide-react";
import type { Model, ModelRef, Provider, ReasoningEffort } from "../../api/bindings";
import { isUsable, useCore } from "../../core/core";
import { useT, type T } from "../../i18n";
import { fmtPricePerM, fmtTokens } from "../../lib/format";
import { usePrefs, type Lang } from "../../lib/prefs";
import { navigate } from "../../lib/router";
import { cn } from "../../lib/utils";
import { vendorName } from "../../lib/vendor";
import { useShell } from "../../app/shell-context";
import { Button } from "../../components/ui/button";
import { menuItemClass, popoverClass } from "../../components/ui/misc";
import { levelText, useModelName } from "./MessageView";

export function priceText(t: T, m: Model, p: Provider, lang: Lang) {
  if (p.kind === "local") return t("chat.model.local");
  if (!m.price) return t("chat.model.noPrice");
  return t("chat.model.price", { input: fmtPricePerM(m.price.input, lang), output: fmtPricePerM(m.price.output, lang) });
}

/** Design §5.6.4: popover + combobox (cmdk), grouped by provider, with unavailable ones explained. */
export function ModelPicker({
  value,
  onChange,
  open,
  onOpenChange,
  disabled,
  agentDefault,
  side = "top",
  noCli,
}: {
  /** Leave out the agent CLIs: the utility model is never one (SRS §8.1). */
  noCli?: boolean;
  value: ModelRef | null;
  /** The agent's default model, labelled "padrão do agente" (design 5.10.1). */
  agentDefault?: ModelRef | null;
  side?: "top" | "bottom";
  onChange: (ref: ModelRef) => void;
  open: boolean;
  onOpenChange: (o: boolean) => void;
  disabled?: boolean;
}) {
  const t = useT();
  const { lang } = usePrefs();
  const core = useCore();
  const shell = useShell();
  const name = useModelName();
  const current = value ? core.providers?.find((p) => p.id === value.provider_id) : undefined;
  const itemClass = "flex cursor-default items-center gap-2 rounded-sm px-2 py-1.5 data-[selected=true]:bg-sunken data-[disabled=true]:opacity-50";

  return (
    <Pop.Root open={open} onOpenChange={onOpenChange}>
      <Pop.Trigger asChild>
        <Button size="sm" variant="ghost" disabled={disabled} aria-label={`${t("chat.model.label")}: ${value ? name(value) : t("chat.model.none")}`} className="max-w-72">
          <span className="truncate">
            {value ? name(value) : t("chat.model.none")}
            {current && <span className="text-muted"> · {current.label}</span>}
          </span>
          <ChevronDown aria-hidden />
        </Button>
      </Pop.Trigger>
      <Pop.Portal>
        <Pop.Content align="start" side={side} sideOffset={6} className={cn(popoverClass, "w-96 max-w-[calc(100vw-32px)] p-0")}>
          <Command label={t("chat.model.label")} className="flex flex-col">
            <Command.Input placeholder={t("chat.model.search")} aria-label={t("chat.model.search")} className="h-10 border-b border-border bg-transparent px-3 outline-none" />
            <Command.List className="max-h-80 overflow-y-auto p-1">
              <Command.Empty className="px-2 py-3 text-muted">{t("chat.model.empty")}</Command.Empty>
              {(core.providers ?? []).filter((p) => !noCli || p.kind !== "cli").map((p) => {
                const list = core.models[p.id];
                const models = list && "models" in list ? list.models : [];
                return (
                  <Command.Group key={p.id} heading={p.label} className="[&_[cmdk-group-heading]]:px-2 [&_[cmdk-group-heading]]:py-1 [&_[cmdk-group-heading]]:text-xs [&_[cmdk-group-heading]]:uppercase [&_[cmdk-group-heading]]:text-muted">
                    {isUsable(p) ? (
                      models.map((m) => {
                        const selected = value?.provider_id === p.id && value.model_id === m.id;
                        return (
                          <Command.Item
                            key={m.id}
                            value={`${p.id}/${m.id}`}
                            keywords={[m.label, p.label, vendorName(p.vendor, t)]}
                            onSelect={() => {
                              onChange({ provider_id: p.id, model_id: m.id });
                              onOpenChange(false);
                            }}
                            className={itemClass}
                          >
                            <Check aria-hidden className={cn("size-4", !selected && "invisible")} />
                            <span className="flex-1 truncate">
                              {m.label}
                              {agentDefault?.provider_id === p.id && agentDefault.model_id === m.id && <span className="text-xs text-muted"> · {t("chat.model.agentDefault")}</span>}
                            </span>
                            <span className="tabular text-xs text-muted">
                              {m.context_window ? `${fmtTokens(m.context_window, lang)} · ` : ""}
                              {priceText(t, m, p, lang)}
                            </span>
                          </Command.Item>
                        );
                      })
                    ) : (
                      <Command.Item
                        value={`${p.id}/unavailable`}
                        keywords={[p.label]}
                        onSelect={() => {
                          onOpenChange(false);
                          navigate({ page: "providers", id: p.id });
                        }}
                        className={cn(itemClass, "text-muted")}
                      >
                        <span className="invisible size-4" />
                        {t("chat.model.unavailable")}
                      </Command.Item>
                    )}
                  </Command.Group>
                );
              })}
              <Command.Separator className="my-1 h-px bg-border" />
              <Command.Item
                value="add-provider"
                onSelect={() => {
                  onOpenChange(false);
                  shell.openAddProvider();
                }}
                className={itemClass}
              >
                <Plus aria-hidden className="size-4" />
                {t("chat.model.add")}
              </Command.Item>
            </Command.List>
          </Command>
        </Pop.Content>
      </Pop.Portal>
    </Pop.Root>
  );
}

/** Reasoning level (design §5.6.4): only when the catalog declares levels for the model. */
export function ReasoningPicker({
  levels,
  value,
  onChange,
}: {
  levels: ReasoningEffort[];
  value: ReasoningEffort | null;
  onChange: (l: ReasoningEffort) => void;
}) {
  const t = useT();
  if (!levels.length || !value) return null;
  return (
    <Menu.Root>
      <Menu.Trigger asChild>
        <Button size="sm" variant="ghost">
          {t("chat.reasoning.label", { level: levelText(t, value) })}
          <ChevronDown aria-hidden />
        </Button>
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Content side="top" align="start" sideOffset={6} className={popoverClass}>
          <Menu.RadioGroup value={value} onValueChange={(v) => onChange(v as ReasoningEffort)}>
            {levels.map((l) => (
              <Menu.RadioItem key={l} value={l} className={menuItemClass}>
                <Menu.ItemIndicator className="absolute">
                  <Check aria-hidden className="size-4" />
                </Menu.ItemIndicator>
                <span className="pl-6">{levelText(t, l)}</span>
              </Menu.RadioItem>
            ))}
          </Menu.RadioGroup>
        </Menu.Content>
      </Menu.Portal>
    </Menu.Root>
  );
}
