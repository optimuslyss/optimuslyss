import { useRef, useState, type FormEvent, type KeyboardEvent, type ReactNode } from "react";
import { SendHorizontal, Square } from "lucide-react";
import { useT } from "../../i18n";
import { IconButton } from "../../components/ui/misc";
import { drafts } from "./session";

/**
 * Design §5.6.4 compositor. Enter sends, Shift+Enter breaks the line, Enter during IME
 * composition never sends; while a reply runs, typing is allowed but Enter does not send.
 */
export function Composer({
  draftKey,
  disabled,
  loading,
  busy,
  hint,
  onSend,
  onStop,
  children,
}: {
  draftKey: string;
  disabled?: boolean;
  /** History still loading: typing is fine, sending waits. */
  loading?: boolean;
  busy: boolean;
  hint?: string;
  onSend: (text: string) => Promise<boolean>;
  onStop: () => void;
  children?: ReactNode;
}) {
  const t = useT();
  const [text, setText] = useState(() => drafts.get(draftKey) ?? "");
  const ref = useRef<HTMLTextAreaElement>(null);
  const canSend = !disabled && !loading && !busy && text.trim().length > 0;

  function update(v: string) {
    setText(v);
    drafts.set(draftKey, v);
    const el = ref.current;
    if (el) {
      el.style.height = "auto";
      el.style.height = `${Math.min(el.scrollHeight, innerHeight * 0.4)}px`;
    }
  }

  async function submit(e?: FormEvent) {
    e?.preventDefault();
    if (!canSend) return;
    const value = text;
    update("");
    if (!(await onSend(value))) update(value);
    ref.current?.focus();
  }

  function onKeyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (e.key !== "Enter" || e.shiftKey || e.nativeEvent.isComposing || e.keyCode === 229) return;
    e.preventDefault();
    void submit();
  }

  return (
    <form aria-label={t("chat.composer.form")} data-region onSubmit={submit} className="mx-auto w-full max-w-content px-4 pb-3">
      <div className="flex flex-col gap-2 rounded-xl border border-border-strong bg-surface p-2 focus-within:border-ring">
        <textarea
          id="composer"
          ref={ref}
          aria-label={t("chat.composer.label")}
          placeholder={t("chat.composer.placeholder")}
          rows={2}
          value={text}
          disabled={disabled}
          onChange={(e) => update(e.target.value)}
          onKeyDown={onKeyDown}
          className="w-full resize-none bg-transparent px-1 text-md outline-none disabled:opacity-50"
        />
        <div className="flex flex-wrap items-center gap-1">
          {children}
          <span className="flex-1" />
          {busy ? (
            <IconButton label={t("chat.composer.stop")} variant="secondary" className="rounded-full" onClick={onStop}>
              <Square aria-hidden />
            </IconButton>
          ) : (
            <IconButton label={t("chat.composer.send")} variant="primary" className="rounded-full" type="submit" disabled={!canSend}>
              <SendHorizontal aria-hidden />
            </IconButton>
          )}
        </div>
      </div>
      <p className="mt-1 text-xs text-muted">{hint ?? t(busy ? "chat.composer.hintBusy" : "chat.composer.hint")}</p>
    </form>
  );
}
