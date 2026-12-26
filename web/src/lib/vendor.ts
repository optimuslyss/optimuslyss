import type { ModelList, Provider, Vendor } from "../api/bindings";
import type { Status } from "../components/ui/misc";
import { errorText, type MessageKey, type T } from "../i18n";

/** Vendor names are never translated, except the generic "compatible" family (design §5). */
export function vendorName(v: Vendor, t: T) {
  const names: Record<Vendor, string> = {
    anthropic: "Anthropic",
    openai: "OpenAI",
    gemini: "Google Gemini",
    openrouter: "OpenRouter",
    openai_compat: t("providers.add.vendor.openai_compat"),
    ollama: "Ollama",
    lmstudio: "LM Studio",
    claude_code: "Claude Code",
    codex: "Codex",
    opencode: "OpenCode",
    antigravity: "Antigravity",
  };
  return names[v];
}

/** Host only, no path or query (design §9). */
export function hostOf(url: string | null) {
  return url && URL.canParse(url) ? new URL(url).host : "";
}

/** Provider state as icon + text (design §5.2 table). A local in `error` is "Parado". */
export function providerStatus(p: Provider, testing: boolean, models?: ModelList | { code: string }): { status: Status; label: MessageKey } {
  if (testing) return { status: "busy", label: "providers.status.testing" };
  if (hasNoModels(p, models)) return { status: "stopped", label: "providers.status.noModels" };
  switch (p.status) {
    case "connected":
    case "detected":
      return { status: "ok", label: p.kind === "local" ? "providers.status.running" : "providers.status.connected" };
    case "key_lost":
      return { status: "error", label: "providers.status.keyLost" };
    case "blocked":
      return { status: "error", label: "providers.status.blocked" };
    default:
      return p.kind === "local" ? { status: "stopped", label: "providers.status.stopped" } : { status: "error", label: "providers.status.error" };
  }
}

/** A local server that answers but has no model: told by `status_detail` or by `model.list`. */
export function hasNoModels(p: Provider, models: ModelList | { code: string } | undefined) {
  if (p.kind !== "local") return false;
  if (p.status === "error") return p.status_detail === "local_no_models";
  return !!models && ("models" in models ? models.models.length === 0 : models.code === "local_no_models");
}

/**
 * Why a provider is in `error`, in plain words. The core stores the error code in
 * `status_detail` (b4); an older free-text detail is shown as it is.
 */
export function problemText(p: Provider, t: T) {
  const vendor = vendorName(p.vendor, t);
  const host = hostOf(p.base_url);
  const code = p.status_detail ?? (p.kind === "local" ? "local_unreachable" : "unknown");
  if (p.kind === "local" && code === "local_unreachable") return t("providers.local.stopped", { vendor, address: p.base_url ?? "" });
  if (!/^[a-z_]+$/.test(code)) return code;
  return errorText(t, { code, message_key: `errors.${code}`, params: {} }, { vendor, host: host || vendor });
}
