import "../../i18n/studio";
import { useDeferredValue, useId, useState } from "react";
import { Check } from "lucide-react";
import type { AgentIcon } from "../../api/bindings";
import { useT } from "../../i18n";
import { isHexColor, PRESETS } from "../../lib/avatars";
import { usePrefs } from "../../lib/prefs";
import { cn } from "../../lib/utils";
import { Button } from "../../components/ui/button";
import { Dialog } from "../../components/ui/dialog";
import { inputClass } from "../../components/ui/field";
import { TabPanel, Tabs } from "../../components/ui/tabs";
import { AgentAvatar, type AvatarSize } from "../../components/agent-avatar";

export type AvatarChoice = { icon: AgentIcon } | { upload: { base64: string; preview: string } };

const EMOJI = ["🧭", "🛠️", "🔍", "📚", "✍️", "🎨", "📊", "🧪", "🗂️", "🌐", "💬", "🛡️", "⚙️", "🎓", "📅", "🧩", "🔭", "📐", "🧮", "📝", "🗺️", "🔧", "💡", "🌱"];
const SIZES: AvatarSize[] = [64, 40, 32, 20];
const MAX_BYTES = 5 * 1024 * 1024;
/** The interface shrinks the picture before sending it (plan D-M2-8): less to decode in the core. */
const MAX_SIDE = 512;

/** Exactly one grapheme (a family or a flag is one), design 5.4.1. */
export function oneGrapheme(text: string) {
  const v = text.trim();
  if (!v) return false;
  const parts = [...new Intl.Segmenter(undefined, { granularity: "grapheme" }).segment(v)];
  return parts.length === 1 && /\p{Extended_Pictographic}|\p{Regional_Indicator}/u.test(v);
}

/** Centre square, at most 512 px, as PNG base64 (no `data:` prefix). */
async function shrink(file: File): Promise<{ base64: string; preview: string }> {
  const bitmap = await createImageBitmap(file);
  const side = Math.min(bitmap.width, bitmap.height);
  const out = Math.min(side, MAX_SIDE);
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = out;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("no canvas");
  ctx.drawImage(bitmap, (bitmap.width - side) / 2, (bitmap.height - side) / 2, side, side, 0, 0, out, out);
  bitmap.close();
  const preview = canvas.toDataURL("image/png");
  return { base64: preview.slice(preview.indexOf(",") + 1), preview };
}

/**
 * Design 5.4.1, loaded only when opened. Avatars (the 16 built-in ones with any colour), emoji,
 * or an image of the user's. Previews at the four sizes of use.
 */
export function AvatarPicker({
  open,
  onOpenChange,
  name,
  agentId,
  value,
  onPick,
}: {
  open: boolean;
  onOpenChange: (o: boolean) => void;
  name: string;
  agentId?: string;
  value: AgentIcon;
  onPick: (c: AvatarChoice) => void;
}) {
  const t = useT();
  const { lang } = usePrefs();
  const base = useId();
  const [tab, setTab] = useState<"presets" | "emoji" | "image">(value.kind === "preset" ? "presets" : value.kind === "emoji" ? "emoji" : "image");
  // One choice per tab: "Usar" takes the one of the tab in view.
  const [preset, setPreset] = useState<string>(value.kind === "preset" ? value.id : PRESETS[0].id);
  const [emoji, setEmoji] = useState<string | undefined>(value.kind === "emoji" ? value.value : undefined);
  const [color, setColorState] = useState(value.kind === "preset" ? value.color : PRESETS[0].color);
  // Dragging the colour repaints 16 shapes: React may skip the steps in between.
  const gridColor = useDeferredValue(color);
  // What the hex field shows while typing; the colour follows once it is a valid #rrggbb.
  const [hex, setHex] = useState(color);
  const setColor = (c: string) => {
    setColorState(c);
    setHex(c);
  };
  const [custom, setCustom] = useState("");
  const [customError, setCustomError] = useState<string>();
  const [upload, setUpload] = useState<{ base64: string; preview: string }>();
  const [imageError, setImageError] = useState<string>();
  const [focusedPreset, setFocusedPreset] = useState<string>();
  const [busy, setBusy] = useState(false);
  const presetName = (id: string) => {
    const p = PRESETS.find((x) => x.id === id);
    return p ? (lang === "en" ? p.en : p.pt) : id;
  };
  const current: AgentIcon | undefined = tab === "presets" ? { kind: "preset", id: preset, color } : tab === "emoji" && emoji ? { kind: "emoji", value: emoji } : undefined;

  async function onFile(file: File | undefined) {
    setImageError(undefined);
    setUpload(undefined);
    if (!file) return;
    if (!["image/png", "image/jpeg", "image/webp"].includes(file.type)) return setImageError(t("avatar.image.badType"));
    if (file.size > MAX_BYTES) return setImageError(t("avatar.image.tooBig"));
    setBusy(true);
    try {
      setUpload(await shrink(file));
    } catch {
      setImageError(t("avatar.image.unreadable"));
    } finally {
      setBusy(false);
    }
  }

  const use = () => {
    if (tab === "image") {
      if (upload) onPick({ upload });
    } else if (current) onPick({ icon: current });
    onOpenChange(false);
  };

  const preview = (size: AvatarSize) => (
    <span key={size} role="img" aria-label={t("avatar.previewSize", { size })}>
      {tab === "image" && upload ? (
        <img src={upload.preview} alt="" width={size} height={size} className="rounded-md border border-border" />
      ) : (
        <AgentAvatar icon={current ?? value} name={name} agent={agentId && !current && value.kind === "image" ? { id: agentId, name, icon: value, archived_at: null } : undefined} size={size} />
      )}
    </span>
  );

  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={t("avatar.title", { name: name || "…" })} className="max-w-xl">
      <Tabs
        base={base}
        label={t("avatar.tabs")}
        value={tab}
        onSelect={setTab}
        items={[
          { id: "presets", label: t("avatar.tab.presets") },
          { id: "emoji", label: t("avatar.tab.emoji") },
          { id: "image", label: t("avatar.tab.image") },
        ]}
      />
      <TabPanel base={base} id={tab} className="flex flex-col gap-3 outline-none">
        {tab === "presets" && (
          <>
            <div role="radiogroup" aria-label={t("avatar.tab.presets")} className="grid grid-cols-4 gap-1 min-[480px]:grid-cols-8">
              {PRESETS.map((p) => {
                const selected = preset === p.id;
                return (
                  <label
                    key={p.id}
                    className={cn("relative flex size-14 cursor-pointer items-center justify-center rounded-md has-[:focus-visible]:outline has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-ring", selected && "ring-2 ring-primary")}
                  >
                    <input
                      type="radio"
                      name={`${base}-preset`}
                      checked={selected}
                      aria-label={presetName(p.id)}
                      onFocus={() => setFocusedPreset(p.id)}
                      onChange={() => {
                        setPreset(p.id);
                        setFocusedPreset(p.id);
                      }}
                      className="sr-only"
                    />
                    <AgentAvatar icon={{ kind: "preset", id: p.id, color: gridColor }} name={presetName(p.id)} size={40} />
                    {selected && <Check aria-hidden className="absolute right-0.5 top-0.5 size-3 rounded-full bg-primary text-primary-foreground" />}
                  </label>
                );
              })}
            </div>
            <p aria-hidden className="h-5 text-sm text-muted">
              {presetName(focusedPreset ?? preset)}
            </p>
            <div className="flex items-center gap-2">
              <label htmlFor={`${base}-color`} className="text-sm font-medium">
                {t("avatar.color")}
              </label>
              {/* Any colour (plan §3.5): the native picker, plus the hex for typing or pasting. */}
              <input id={`${base}-color`} type="color" value={color} onChange={(e) => setColor(e.target.value)} className="h-control w-12 cursor-pointer rounded-md border border-border-strong bg-surface" aria-describedby={`${base}-color-hint`} />
              <input
                aria-label={`${t("avatar.color")} (#rrggbb)`}
                value={hex}
                maxLength={7}
                onChange={(e) => {
                  setHex(e.target.value);
                  if (isHexColor(e.target.value)) setColorState(e.target.value.toLowerCase());
                }}
                onBlur={() => setHex(color)}
                className={cn(inputClass, "w-28 font-mono")}
              />
            </div>
            <p id={`${base}-color-hint`} className="text-xs text-muted">
              {t("avatar.color.hint")}
            </p>
          </>
        )}
        {tab === "emoji" && (
          <>
            <div role="radiogroup" aria-label={t("avatar.emoji.suggested")} className="grid grid-cols-8 gap-1">
              {EMOJI.map((e) => {
                const selected = emoji === e;
                return (
                  <label key={e} className={cn("flex size-11 cursor-pointer items-center justify-center rounded-md text-2xl hover:bg-sunken has-[:focus-visible]:outline has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-ring", selected && "ring-2 ring-primary")}>
                    <input type="radio" name={`${base}-emoji`} checked={selected} aria-label={e} onChange={() => setEmoji(e)} className="sr-only" />
                    <span aria-hidden>{e}</span>
                  </label>
                );
              })}
            </div>
            <div className="flex flex-col gap-1">
              <label htmlFor={`${base}-custom`} className="text-sm font-medium">
                {t("avatar.emoji.custom")}
              </label>
              <input
                id={`${base}-custom`}
                value={custom}
                aria-invalid={customError ? true : undefined}
                aria-describedby={customError ? `${base}-custom-error` : undefined}
                onChange={(e) => {
                  const v = e.target.value;
                  setCustom(v);
                  if (!v.trim()) return setCustomError(undefined);
                  if (oneGrapheme(v)) {
                    setCustomError(undefined);
                    setEmoji(v.trim());
                  } else setCustomError(t("avatar.emoji.invalid"));
                }}
                className={cn(inputClass, "w-32 text-lg")}
              />
              {customError && (
                <p id={`${base}-custom-error`} className="text-sm text-destructive">
                  {customError}
                </p>
              )}
            </div>
          </>
        )}
        {tab === "image" && (
          <div className="flex flex-col items-start gap-2">
            <label className={cn(inputClass, "inline-flex h-control w-auto cursor-pointer items-center font-medium has-[:focus-visible]:outline has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-ring")}>
              {t("avatar.image.choose")}
              <input type="file" accept="image/png,image/jpeg,image/webp" className="sr-only" onChange={(e) => void onFile(e.target.files?.[0])} aria-describedby={`${base}-image-hint`} />
            </label>
            <p id={`${base}-image-hint`} className="text-xs text-muted">
              {t("avatar.image.hint")}
            </p>
            {imageError && (
              <p role="alert" className="text-sm text-destructive">
                {imageError}
              </p>
            )}
          </div>
        )}
      </TabPanel>
      <div className="flex flex-wrap items-end gap-3">
        <span className="text-sm text-muted">{t("avatar.preview")}</span>
        {SIZES.map(preview)}
      </div>
      <div className="flex justify-end gap-2">
        <Button onClick={() => onOpenChange(false)}>{t("common.cancel")}</Button>
        <Button variant="primary" loading={busy} disabled={tab === "image" ? !upload : !current || !!(tab === "emoji" && customError)} onClick={use}>
          {t("avatar.use")}
        </Button>
      </div>
    </Dialog>
  );
}
