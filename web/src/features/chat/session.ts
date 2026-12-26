import type { ModelRef } from "../../api/bindings";
import { pendingTurns } from "../../core/pending";
import { navigate } from "../../lib/router";

/**
 * Session memory of the chat screen (design §5.6.4): drafts per thread and the last model
 * chosen, which becomes the default of the next new chat. Memory only, never disk.
 */
export const drafts = new Map<string, string>();
let lastModel: ModelRef | undefined;
let lastAgent: string | undefined;

/** One-shot asks to the next conversation view: open the agent picker (Ctrl+Shift+N), focus an approval (Ctrl+Shift+A). */
export const nextView: { pickAgent?: boolean; approvalId?: string } = {};

/** The model chosen for a project session that has no message yet. */
export const sessionModels = new Map<string, ModelRef>();

export function getLastAgent() {
  return lastAgent;
}

export function setLastAgent(id: string) {
  lastAgent = id;
}

/** "Nova conversa" from an agent: a new chat with it. */
export function startChatWithAgent(id: string) {
  lastAgent = id;
  navigate({ page: "chat" });
}

export function getLastModel() {
  return lastModel;
}

export function setLastModel(ref: ModelRef) {
  lastModel = ref;
}

/** "Começar conversa" from a provider: a new chat with that model. */
export function startChatWith(ref: ModelRef) {
  lastModel = ref;
  navigate({ page: "chat" });
}

/** Tests start from a clean session. */
export function resetSession() {
  drafts.clear();
  sessionModels.clear();
  pendingTurns.clear();
  lastModel = undefined;
  lastAgent = undefined;
  delete nextView.pickAgent;
  delete nextView.approvalId;
}
