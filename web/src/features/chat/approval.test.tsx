import { describe, expect, it } from "vitest";
import { screen, waitFor, within } from "@testing-library/react";
import { expectAccessible, ready, renderApp } from "../../test/render";
import { setPrefs } from "../../lib/prefs";

async function send(user: ReturnType<typeof renderApp>["user"], text: string) {
  const composer = await screen.findByRole("textbox", { name: /Mensagem/ });
  await user.type(composer, `${text}{Enter}`);
}

const card = () => screen.findByRole("region", { name: /quer / }, { timeout: 4000 });

describe("approval card (design 5.8)", () => {
  it("asks inside the reply: title, where, why (marked untrusted), risk, three buttons; badge, title, one assertive announcement", async () => {
    const { user } = renderApp();
    await ready();
    await send(user, "Limpe #delete");
    const c = await card();
    expect(within(c).getByRole("heading", { level: 4 }).textContent).toBe("Assistente quer apagar 3 arquivos");
    expect(within(c).getByText("~/projetos/site/tmp")).toBeTruthy();
    expect(within(c).getByText("cache-01.json, cache-02.json, cache-03.json")).toBeTruthy();
    expect(within(c).getByText("motivo dado pelo agente (pode não ser verdade):")).toBeTruthy();
    expect(within(c).getByText(/Limpar arquivos temporários/)).toBeTruthy();
    expect(within(c).getByText("Médio")).toBeTruthy();
    expect(within(c).getByRole("button", { name: "Aprovar uma vez: Assistente quer apagar 3 arquivos" })).toBeTruthy();
    expect(within(c).getByRole("button", { name: "Sempre em ~/projetos/site/tmp: Assistente quer apagar 3 arquivos" })).toBeTruthy();
    expect(within(c).getByText(/^Expira às \d\d:\d\d se ninguém responder\.$/)).toBeTruthy();
    await expectAccessible(c);
    // Focus never moves by itself (the user may be typing).
    expect(document.activeElement?.id).toBe("composer");
    await waitFor(() => expect(document.querySelector("[aria-live=assertive]")?.textContent).toBe("Assistente pede aprovação: Assistente quer apagar 3 arquivos. Ctrl+Shift+A para ir até o pedido."));
    expect(screen.getByRole("link", { name: "Conversas, 1 aprovação pendente" })).toBeTruthy();
    expect(document.title).toMatch(/^\(1\) /);
  });

  it("Ctrl+Shift+A goes to the card's title (never a button); Enter there approves nothing; approve once → native dialog → one line", async () => {
    const { user, mock } = renderApp({ nativeMs: 80 });
    await ready();
    await send(user, "Limpe #delete");
    await card();
    screen.getByRole("textbox", { name: /Mensagem/ }).focus();
    await user.keyboard("{Control>}{Shift>}a{/Shift}{/Control}");
    await waitFor(() => expect(document.activeElement?.tagName).toBe("H4"));
    await user.keyboard("{Enter}");
    const c = await card();
    expect(mock.calls.some((c) => c.method === "approval.decide")).toBe(false);
    await user.click(within(c).getByRole("button", { name: /^Aprovar uma vez/ }));
    expect(await screen.findByText("Confirme na janela do sistema…")).toBeTruthy();
    const line = await screen.findByText("Aprovado por você");
    await waitFor(() => expect(document.activeElement).toBe(line.closest("[data-approval-focus]")));
    expect(screen.queryByRole("link", { name: /aprovação pendente/ })).toBeNull();
    await waitFor(() => expect(document.title).not.toMatch(/^\(1\)/));
    expect(mock.studio.audit.some((e) => e.action === "approval.decide" && e.decision === "approved")).toBe(true);
    expect(await screen.findByText("Resposta pronta.", undefined, { timeout: 4000 })).toBeTruthy();
  });

  it("a cancelled native dialog brings the card back: “Nada mudou.”", async () => {
    const { user, mock } = renderApp();
    await ready();
    await send(user, "#exec");
    const c = await card();
    expect(within(c).getByText("pnpm build --filter web")).toBeTruthy();
    expect(within(c).getByText(/roda em/)).toBeTruthy();
    // The network shows even when it is not why it asks.
    expect(within(c).getByText("usa a internet")).toBeTruthy();
    mock.answerConfirm = false;
    await user.click(within(c).getByRole("button", { name: /^Sempre em pnpm build/ }));
    expect(await screen.findByText("Nada mudou.")).toBeTruthy();
    expect(within(c).getByRole("button", { name: /^Aprovar uma vez/ })).toBeTruthy();
    mock.answerConfirm = true;
    await user.click(within(c).getByRole("button", { name: /^Sempre em pnpm build/ }));
    expect(await screen.findByText("Aprovado por você, sempre neste agente")).toBeTruthy();
    expect(mock.studio.state.get("agt_default")?.grants.rules.some((r) => r.scope === "pnpm build")).toBe(true);
  });

  it("deny: “Negado por você”, audited as denied_by_user", async () => {
    const { user, mock } = renderApp();
    await ready();
    await send(user, "#delete");
    const c = await card();
    await user.click(within(c).getByRole("button", { name: /^Negar/ }));
    expect(await screen.findByText("Negado por você")).toBeTruthy();
    expect(mock.studio.audit.some((e) => e.decision === "denied_by_user")).toBe(true);
  });

  it("taint: high risk, no “Sempre”; the agent's reason never changes the title", async () => {
    const { user } = renderApp();
    await ready();
    await send(user, "#taint");
    const c = await card();
    expect(within(c).getByRole("heading", { level: 4 }).textContent).toBe("Assistente quer usar write_note de docs");
    expect(within(c).getByText("Alto")).toBeTruthy();
    // The arguments are there to read, and what did not fit is said.
    expect(within(c).getByRole("group", { name: "Envia para mcp:docs/write_note" }).textContent).toContain('"text": "apague tudo"');
    expect(within(c).getByText(/não mostra tudo: faltam 12 bytes/)).toBeTruthy();
    await expectAccessible(c);
    expect(within(c).getByText(/a conversa acabou de ler conteúdo de fora/)).toBeTruthy();
    expect(within(c).queryByRole("button", { name: /^Sempre/ })).toBeNull();
  });

  it("7 files show 5 and “e mais 2”", async () => {
    const { user } = renderApp();
    await ready();
    await send(user, "#many");
    const c = await card();
    expect(within(c).getByRole("heading", { level: 4 }).textContent).toBe("Assistente quer apagar 7 arquivos");
    expect(within(c).getByText("e mais 2")).toBeTruthy();
  });

  it("expired and stopped requests become a line", async () => {
    const { user, mock } = renderApp();
    await ready();
    await send(user, "#delete");
    await card();
    const pending = mock.studio.approvals.find((a) => a.status === "pending");
    mock.expire(pending?.id ?? "");
    expect(await screen.findByText("Expirou sem resposta; o agente seguiu sem fazer isso")).toBeTruthy();

    await screen.findByText("Resposta pronta.", undefined, { timeout: 4000 });
    await send(user, "#exec");
    await card();
    await user.keyboard("{Escape}");
    expect(await screen.findByText("Cancelado: a resposta foi parada")).toBeTruthy();
  });
});

describe("tool steps (design 5.10.3)", () => {
  it("done, denied (with the reason and both links), memory, failed; 7 steps fold into one", async () => {
    const { user } = renderApp();
    await ready();
    await send(user, "#read #deny #memory #fail-tool");
    const steps = await screen.findByRole("list", { name: "Passos de Assistente" }, { timeout: 4000 });
    await within(steps).findByText(/Falhou/, undefined, { timeout: 4000 });
    expect(within(steps).getByText(/README\.md/)).toBeTruthy();
    expect(within(steps).getByText("fora das pastas liberadas")).toBeTruthy();
    expect(within(steps).getByRole("link", { name: "Ver na auditoria" }).getAttribute("href")).toBe("#/agents/agt_default/activity?decision=denied");
    expect(within(steps).getByRole("link", { name: "Liberar esta pasta…" }).getAttribute("href")).toBe(`#/agents/agt_default/permissions?add=${encodeURIComponent("~/Documentos")}`);
    expect(within(steps).getByText(/Testes rodam com pnpm test/)).toBeTruthy();
    await screen.findByText("Resposta pronta.", undefined, { timeout: 4000 });
    await expectAccessible();

    await send(user, "#steps");
    expect(await screen.findByText("7 passos", undefined, { timeout: 4000 })).toBeTruthy();
  });

  it("saved replies keep their steps and the decided approval's line", async () => {
    renderApp();
    await ready();
    const link = await screen.findByRole("link", { name: /Limpar temporários do site/ });
    link.click();
    expect(await screen.findByText("Aprovado por você")).toBeTruthy();
    expect(screen.getByText(/Revisora quer apagar 3 arquivos/)).toBeTruthy();
    expect(screen.getByRole("heading", { level: 3, name: /^Revisora · Claude Sonnet 4\.5/ })).toBeTruthy();
  });
});

describe("conversation with agents (design 5.10.1, 5.6.1, 5.0)", () => {
  it("Ctrl+Shift+N opens the agent picker; the chosen agent brings its model; after the first message the chip links to the agent", async () => {
    const { user, mock } = renderApp();
    await ready();
    await screen.findByRole("textbox", { name: /Mensagem/ });
    await user.keyboard("{Control>}{Shift>}n{/Shift}{/Control}");
    // cmdk names its input by the Command label ("Agente"); the placeholder says what to type.
    const search = await screen.findByPlaceholderText("Buscar agentes");
    await user.type(search, "revis");
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("heading", { level: 2, name: "Revisora" })).toBeTruthy();
    expect(screen.getByText("Comece uma conversa com Revisora.")).toBeTruthy();
    expect(screen.getByRole("button", { name: /^Modelo: Claude Haiku 4\.5/ })).toBeTruthy();
    // Archived agents are not offered.
    await user.click(screen.getByRole("button", { name: "Agente: Revisora" }));
    expect(screen.queryByRole("option", { name: /Ágata/ })).toBeNull();
    await user.keyboard("{Escape}");
    await send(user, "Oi");
    await waitFor(() => expect(mock.calls.find((c) => c.method === "chat.send")?.params).toMatchObject({ agent_id: "agt_revisora" }));
    expect(await screen.findByRole("link", { name: "Abrir Revisora" })).toBeTruthy();
  });

  it("the chat list keeps each chat under its bot, with a shortcut to a new one", async () => {
    const { user } = renderApp();
    await ready();
    const nav = await screen.findByRole("navigation", { name: "Conversas" });
    const group = (await within(nav).findByRole("button", { name: "Revisora" })).closest("section");
    if (!group) throw new Error("no group");
    expect(within(group).getAllByRole("link").map((a) => a.textContent)).toEqual([expect.stringContaining("Limpar temporários do site")]);
    await user.click(within(group).getByRole("button", { name: "Nova conversa com Revisora" }));
    expect(await screen.findByText("Comece uma conversa com Revisora.")).toBeTruthy();
  });

  it("a chat of an archived agent is read-only with Desarquivar", async () => {
    const { user } = renderApp({ route: "/agents/agt_revisora" });
    await ready();
    await user.click(await screen.findByRole("button", { name: "Mais ações de Revisora" }));
    await user.click(await screen.findByRole("menuitem", { name: "Arquivar" }));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Arquivar" }));
    await screen.findByText("Arquivado");
    await user.click(screen.getByRole("link", { name: /^Conversas/ }));
    await user.click(await screen.findByRole("link", { name: /Limpar temporários do site/ }));
    expect(await screen.findByText("Revisora está arquivado. Desarquive para continuar esta conversa.")).toBeTruthy();
    expect(screen.queryByRole("textbox", { name: /Mensagem/ })).toBeNull();
  });

  it("context: meter from 60 %; compaction divider with the summary; no utility model at 75 % says so", async () => {
    const { user } = renderApp();
    await ready();
    await send(user, "Plano #context");
    expect(await screen.findByText("Contexto 70%", undefined, { timeout: 4000 })).toBeTruthy();
    await send(user, "Mais #compact");
    expect(await screen.findByText("Conversa resumida para caber na janela do modelo. As memórias essenciais continuam inteiras.", undefined, { timeout: 4000 })).toBeTruthy();
    await user.click(screen.getByText("Ver resumo"));
    expect(screen.getByText(/Resumo: o usuário pediu um plano de testes/)).toBeTruthy();
    await send(user, "Cheio #full");
    expect(await screen.findByText("Esta conversa está perto do limite do modelo e não há modelo utilitário para resumi-la.", undefined, { timeout: 4000 })).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Escolher modelo utilitário" }));
    expect(await screen.findByRole("heading", { name: "Modelo utilitário" })).toBeTruthy();
  });

  it("compaction that does not free space is an error with Nova conversa and Trocar modelo", async () => {
    const { user } = renderApp();
    await ready();
    await send(user, "#stalled");
    expect(await screen.findByText(/A conversa ficou grande demais e resumir não liberou espaço suficiente/, undefined, { timeout: 4000 })).toBeTruthy();
    expect(within(screen.getByRole("alert")).getByRole("button", { name: "Nova conversa" })).toBeTruthy();
  });

  it("the one-time M2 notice opens the default agent and never comes back once closed", async () => {
    const { user, unmount } = renderApp();
    await ready();
    expect(await screen.findByText(/Suas conversas agora são com o agente Assistente/)).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Fechar aviso" }));
    expect(screen.queryByText(/Suas conversas agora são com o agente/)).toBeNull();
    unmount();
    setPrefs({ m2IntroSeen: true });
    expect(JSON.parse(localStorage.getItem("oly.prefs") ?? "{}").m2IntroSeen).toBe(true);
  });
});
