import { describe, expect, it, vi } from "vitest";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { expectAccessible, ready, renderApp } from "../../test/render";
import { oneGrapheme } from "./AvatarPicker";

const tab = (name: string) => screen.findByRole("tab", { name: new RegExp(`^${name}`) });

describe("agents: list, create, archive (design 5.1–5.3)", () => {
  it("lists active agents alphabetically, archived ones folded and counted, and passes axe", async () => {
    renderApp({ route: "/agents/agt_default" });
    await ready();
    const nav = await screen.findByRole("navigation", { name: "Agentes" });
    await within(nav).findByText("Revisora");
    const names = within(nav).getAllByRole("link").map((a) => a.querySelector(".font-medium")?.textContent);
    expect(names).toEqual(["Assistente", "Pesquisador", "Revisora", "Ágata, arquivado"]);
    const archived = within(nav).getByText("Arquivados (1)");
    expect(archived.closest("details")?.open).toBe(false);
    // No search below 8 agents (5.1).
    expect(within(nav).queryByRole("searchbox")).toBeNull();
    expect(await screen.findByRole("heading", { level: 1, name: "Assistente" })).toBeTruthy();
    expect(screen.getByRole("tab", { name: "Perfil" }).getAttribute("aria-selected")).toBe("true");
    await expectAccessible();
  });

  it("a failed M2 migration shows the error with its code; chats keep working", async () => {
    renderApp({ route: "/agents", studio: { migrationFails: true } });
    await ready();
    expect(await screen.findByText(/Não foi possível transformar o agente padrão em agente editável.*agent_migration_failed/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Tentar de novo" })).toBeTruthy();
  });

  it("new agent: empty name is an error with focus, a repeated name only warns, then it opens Instruções", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_default" });
    await ready();
    await user.click(await screen.findByRole("button", { name: "Novo agente" }));
    const dialog = await screen.findByRole("dialog", { name: "Novo agente" });
    await user.click(within(dialog).getByRole("button", { name: "Criar" }));
    const name = within(dialog).getByRole("textbox", { name: /Nome/ });
    expect(name.getAttribute("aria-invalid")).toBe("true");
    expect(document.activeElement).toBe(name);
    expect(within(dialog).getByText("Dê um nome ao agente.")).toBeTruthy();
    await user.type(name, "revisora");
    expect(within(dialog).getByText(/Já existe um agente com esse nome/)).toBeTruthy();
    // A suggested role picks its avatar until the user picks one by hand.
    await user.click(within(dialog).getByRole("button", { name: "Usar papel Programador" }));
    expect(within(dialog).getByRole("textbox", { name: "Papel" })).toHaveProperty("value", "Programador");
    expect(dialog.querySelector("img")?.getAttribute("src")).toMatch(/avatars\/developer\.webp$/);
    expect(within(dialog).getByText(/O agente começa vendo só a própria pasta/)).toBeTruthy();
    await expectAccessible(dialog);
    await user.click(within(dialog).getByRole("button", { name: "Criar" }));
    await waitFor(() => expect(location.hash).toMatch(/#\/agents\/agt_\d+\/instructions$/));
    const created = mock.calls.find((c) => c.method === "agent.create")?.params as { name: string; icon: { id: string }; role: string };
    expect(created).toMatchObject({ name: "revisora", role: "Programador", icon: { kind: "preset", id: "developer", color: "#43b649" } });
    await waitFor(() => expect(screen.getByText("Agente revisora criado.")).toBeTruthy());
  });

  it("without a provider the agent is created without a model", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_default", scenario: "empty" });
    await ready();
    await user.click(await screen.findByRole("button", { name: "Novo agente" }));
    const dialog = await screen.findByRole("dialog", { name: "Novo agente" });
    expect(within(dialog).getByText("Adicione um provedor antes de conversar com o agente.")).toBeTruthy();
    await user.type(within(dialog).getByRole("textbox", { name: /Nome/ }), "Nova{Enter}");
    await waitFor(() => expect(mock.calls.some((c) => c.method === "agent.create")).toBe(true));
    expect((mock.calls.find((c) => c.method === "agent.create")?.params as { model: unknown }).model).toBeNull();
  });

  it("the last active agent cannot be archived (the menu says why)", async () => {
    const { user } = renderApp({ route: "/agents/agt_default", scenario: "empty" });
    await ready();
    await user.click(await screen.findByRole("button", { name: "Mais ações de Assistente" }));
    const item = await screen.findByRole("menuitem", { name: /Arquivar/ });
    expect(item.getAttribute("aria-disabled")).toBe("true");
    expect(within(item).getByText("Precisa haver pelo menos um agente ativo para conversar.")).toBeTruthy();
  });

  it("archive asks (not destructive), then the agent is read-only with Desarquivar", async () => {
    const { user } = renderApp({ route: "/agents/agt_revisora" });
    await ready();
    await user.click(await screen.findByRole("button", { name: "Mais ações de Revisora" }));
    await user.click(await screen.findByRole("menuitem", { name: "Arquivar" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Arquivar Revisora?" });
    expect(document.activeElement?.textContent).toBe("Cancelar");
    await user.click(within(dialog).getByRole("button", { name: "Arquivar" }));
    expect(await screen.findByText("Arquivado")).toBeTruthy();
    expect(screen.getByRole("textbox", { name: /Nome/ }).hasAttribute("readonly")).toBe(true);
    await user.click(screen.getByRole("button", { name: "Desarquivar" }));
    await waitFor(() => expect(screen.queryByText("Arquivado")).toBeNull());
  });

  it("duplicate without confirming the extra folders keeps only its own folder and says so", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_revisora" });
    await ready();
    mock.answerConfirm = false;
    await user.click(await screen.findByRole("button", { name: "Mais ações de Revisora" }));
    await user.click(await screen.findByRole("menuitem", { name: "Duplicar" }));
    expect(await screen.findByText(/A cópia foi criada só com a própria pasta/)).toBeTruthy();
    expect(await screen.findByRole("heading", { level: 1, name: "Revisora (cópia)" })).toBeTruthy();
    const copy = mock.studio.agents.find((a) => a.name === "Revisora (cópia)");
    expect(mock.studio.state.get(copy?.id ?? "")?.grants.folders).toHaveLength(1);
    // Memories are never copied (EST-03).
    expect(mock.studio.memories.some((m) => m.agent_id === copy?.id)).toBe(false);
  });
});

describe("agents: profile and avatar (5.4, 5.4.1, 5.12)", () => {
  it("Back with unsaved changes asks too, and Cancelar keeps what was typed", async () => {
    // Stands for the router's listener, there before the page's: a held change must not reach it. (In
    // a browser React leaves the page between the two; jsdom does not, so the lost text would not show.)
    const heard = vi.fn();
    addEventListener("hashchange", heard);
    const { user } = renderApp({ route: "/costs" });
    await ready();
    location.hash = "#/agents/agt_revisora/profile";
    const role = await screen.findByRole("textbox", { name: "Papel" });
    await user.type(role, " sênior");
    heard.mockClear();
    history.back();
    const ask = await screen.findByRole("alertdialog", { name: "Salvar as alterações?" });
    expect(location.hash).toBe("#/agents/agt_revisora/profile");
    expect(heard).not.toHaveBeenCalled();
    await user.click(within(ask).getByRole("button", { name: "Cancelar" }));
    expect(screen.getByRole("textbox", { name: "Papel" })).toHaveProperty("value", "Revisora de código sênior");
    // Back still works, and leaving for good goes where it was going.
    history.back();
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Descartar" }));
    await waitFor(() => expect(location.hash).toBe("#/costs"));
    expect(await screen.findByRole("heading", { level: 1, name: "Custos" })).toBeTruthy();
    removeEventListener("hashchange", heard);
  });

  it("Ctrl+S saves; leaving with changes asks, with Cancelar focused, and Descartar goes on", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_revisora/profile" });
    await ready();
    const desc = await screen.findByRole("textbox", { name: "Descrição" });
    await user.clear(desc);
    await user.type(desc, "Nova descrição");
    expect((await tab("Perfil")).textContent).toContain("•");
    await user.keyboard("{Control>}s{/Control}");
    await waitFor(() => expect(mock.calls.some((c) => c.method === "agent.update")).toBe(true));
    expect(await screen.findByText("Perfil salvo.")).toBeTruthy();

    await user.type(desc, " mais");
    await user.click(await tab("Instruções"));
    const ask = await screen.findByRole("alertdialog", { name: "Salvar as alterações?" });
    expect(within(ask).getByText("Você mudou o perfil de Revisora e ainda não salvou.")).toBeTruthy();
    expect(document.activeElement?.textContent).toBe("Cancelar");
    await user.click(within(ask).getByRole("button", { name: "Descartar" }));
    await waitFor(() => expect(location.hash).toBe("#/agents/agt_revisora/instructions"));
  });

  it("avatar picker: any colour, one emoji only, image errors, previews at the four sizes", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_revisora/profile" });
    await ready();
    await user.click(await screen.findByRole("button", { name: "Trocar avatar" }));
    const dialog = await screen.findByRole("dialog", { name: "Avatar de Revisora" });
    const group = within(dialog).getByRole("radiogroup", { name: "Avatares" });
    expect(within(group).getAllByRole("radio")).toHaveLength(16);
    expect(within(group).getByRole("radio", { name: "Cilindro" })).toHaveProperty("checked", true);
    for (const size of [64, 40, 32, 20]) expect(within(dialog).getByRole("img", { name: `Prévia em ${size} pixels` })).toBeTruthy();
    await expectAccessible(dialog);
    await user.click(within(group).getByRole("radio", { name: "Icosaedro" }));
    const hex = within(dialog).getByRole("textbox", { name: /Cor do avatar/ });
    await user.clear(hex);
    await user.type(hex, "#123abc{Enter}");

    await user.click(within(dialog).getByRole("tab", { name: "Emoji" }));
    const custom = within(dialog).getByRole("textbox", { name: "Ou cole um emoji" });
    await user.type(custom, "🦊🐼");
    expect(within(dialog).getByText("Cole só um emoji.")).toBeTruthy();
    expect(within(dialog).getByRole("button", { name: "Usar este avatar" })).toHaveProperty("disabled", true);
    await user.click(within(dialog).getByRole("tab", { name: "Avatares" }));
    await user.click(within(dialog).getByRole("button", { name: "Usar este avatar" }));
    await user.keyboard("{Control>}s{/Control}");
    await waitFor(() => expect(mock.calls.find((c) => c.method === "agent.update")?.params).toMatchObject({ icon: { kind: "preset", id: "security", color: "#123abc" } }));
  });

  it("image: wrong type and over 5 MB are refused before anything is sent", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_revisora/profile" });
    await ready();
    await user.click(await screen.findByRole("button", { name: "Trocar avatar" }));
    const dialog = await screen.findByRole("dialog", { name: "Avatar de Revisora" });
    await user.click(within(dialog).getByRole("tab", { name: "Imagem" }));
    const input = dialog.querySelector<HTMLInputElement>("input[type=file]");
    if (!input) throw new Error("no file input");
    // The picker's `accept` would hide a GIF; the check behind it is what is tested.
    fireEvent.change(input, { target: { files: [new File(["GIF89a"], "a.gif", { type: "image/gif" })] } });
    expect(await within(dialog).findByText("Esse arquivo não é PNG, JPEG nem WebP.")).toBeTruthy();
    fireEvent.change(input, { target: { files: [new File([new Uint8Array(6 * 1024 * 1024)], "big.png", { type: "image/png" })] } });
    expect(await within(dialog).findByText("A imagem passa de 5 MB. Escolha uma menor.")).toBeTruthy();
    expect(mock.calls.some((c) => c.method === "agent.icon_upload")).toBe(false);
  });

  it("an emoji is one grapheme: a family or a flag counts as one, two emoji or text do not", () => {
    expect(oneGrapheme("👨‍👩‍👧")).toBe(true);
    expect(oneGrapheme("🇧🇷")).toBe(true);
    expect(oneGrapheme("🔭")).toBe(true);
    expect(oneGrapheme("🦊🐼")).toBe(false);
    expect(oneGrapheme("ab")).toBe(false);
  });

  it("an avatar that fails to load becomes the monogram", async () => {
    renderApp({ route: "/agents/agt_revisora/profile" });
    await ready();
    const header = (await screen.findByRole("heading", { level: 1, name: "Revisora" })).closest("div")?.parentElement as HTMLElement;
    const img = header.querySelector("img");
    if (!img) throw new Error("no avatar image");
    act(() => {
      img.dispatchEvent(new Event("error"));
    });
    await waitFor(() => expect(header.querySelector("img")).toBeNull());
    expect(header.textContent).toContain("R");
  });
});

describe("agents: instructions (5.5)", () => {
  it("empty → outline; tokens with ≈; preview renders no HTML; saving confirms the file", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_default/instructions" });
    await ready();
    expect(await screen.findByText(/Instruções dizem ao agente como trabalhar/)).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Começar com um roteiro" }));
    const editor = await screen.findByRole("textbox", { name: "Instruções (AGENTS.md)" });
    expect((editor as HTMLTextAreaElement).value).toMatch(/^# Papel/);
    expect(editor.getAttribute("aria-describedby")).toBeTruthy();
    await user.type(editor, "<b>negrito</b>");
    expect(screen.getByText(/^≈ \d+ tokens · .* da janela do Claude Sonnet 4.5/)).toBeTruthy();
    await user.keyboard("{Control>}{Shift>}p{/Shift}{/Control}");
    expect(await screen.findByText(/<b>negrito<\/b>/)).toBeTruthy();
    await expectAccessible();
    await user.keyboard("{Control>}s{/Control}");
    await waitFor(() => expect(mock.calls.some((c) => c.method === "agent.instructions_put")).toBe(true));
    expect(await screen.findByText("Instruções salvas.")).toBeTruthy();
    expect(mock.studio.state.get("agt_default")?.confirmed).toMatch(/negrito/);
  });

  it("changed outside the app: no local edit reloads by itself and asks to save; with an edit, the conflict offers both texts", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_revisora/instructions" });
    await ready();
    const editor = await screen.findByRole("textbox", { name: "Instruções (AGENTS.md)" });
    mock.studio.editOnDisk("agt_revisora", "# Do disco\n");
    act(() => {
      dispatchEvent(new Event("focus"));
    });
    expect(await screen.findByText(/O AGENTS.md mudou fora do app. O agente continua usando a versão anterior/)).toBeTruthy();
    await waitFor(() => expect((editor as HTMLTextAreaElement).value).toBe("# Do disco\n"));

    await user.type(editor, "meu texto");
    mock.studio.editOnDisk("agt_revisora", "# Outra versão\n");
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(await screen.findByText("O AGENTS.md mudou fora do app depois que você começou a editar.")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Manter o meu" }));
    await waitFor(() => expect(mock.studio.state.get("agt_revisora")?.file).toMatch(/meu texto$/));
  });

  it("over 64 KiB cannot be saved; a write error keeps the text", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_revisora/instructions" });
    await ready();
    const editor = (await screen.findByRole("textbox", { name: "Instruções (AGENTS.md)" })) as HTMLTextAreaElement;
    await user.click(editor);
    await user.paste("x".repeat(64 * 1024 + 1));
    expect(await screen.findByRole("alert")).toHaveProperty("textContent", "As instruções passam de 64 KB. Encurte o texto para salvar.");
    expect(screen.queryByRole("button", { name: "Salvar" })).toBeNull();
    await user.clear(editor);
    await user.type(editor, "#write-fail");
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(await screen.findByText(/Não foi possível salvar .*AGENTS.md/)).toBeTruthy();
    expect(editor.value).toBe("#write-fail");
    expect(mock.studio.state.get("agt_revisora")?.file).not.toBe("#write-fail");
  });
});

describe("agents: memory (5.6)", () => {
  it("isolation, budget, create, move with announcement, and axe", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_default/memory" });
    await ready();
    expect(await screen.findByText("Só Assistente lê estas memórias. Outros agentes não.")).toBeTruthy();
    await screen.findByText("O Jean prefere respostas curtas e em português.");
    expect(screen.getByText(/\d+ de 1\.500 tokens/)).toBeTruthy();
    await expectAccessible();
    await user.click(screen.getByRole("button", { name: "Nova memória" }));
    await user.type(screen.getByRole("textbox", { name: "Texto da memória" }), "Prefere tabelas.");
    await user.click(screen.getByRole("checkbox", { name: "Essencial (o agente lê sempre)" }));
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    await screen.findByText("Prefere tabelas.");
    expect(mock.studio.memories.find((m) => m.body === "Prefere tabelas.")).toMatchObject({ tier: "core", author: "user", user_locked: true });

    const row = screen.getByText("O cliente X usa o fuso de Lisboa.").closest("li") as HTMLElement;
    await user.click(within(row).getByRole("button", { name: "Mais ações da memória" }));
    await user.click(await screen.findByRole("menuitem", { name: "Tornar essencial" }));
    expect(await screen.findByText("Movida para essenciais.")).toBeTruthy();
    expect(mock.studio.memories.find((m) => m.body.startsWith("O cliente X"))?.tier).toBe("core");
  });

  it("editing an agent's memory says it gets pinned; Ctrl+Enter saves it pinned", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_default/memory" });
    await ready();
    const row = (await screen.findByText("Testes deste repositório rodam com pnpm test.")).closest("li") as HTMLElement;
    await user.click(within(row).getByRole("button", { name: "Editar" }));
    expect(screen.getByText("Ao salvar, ela fica fixada: o agente não altera o que você corrigiu.")).toBeTruthy();
    await user.type(screen.getByRole("textbox", { name: "Texto da memória" }), " Sempre.");
    await user.keyboard("{Control>}{Enter}{/Control}");
    await waitFor(() => expect(mock.studio.memories.find((m) => m.body.endsWith("Sempre."))?.user_locked).toBe(true));
  });

  it("delete waits for Desfazer (focus on it); undo keeps it; leaving the tab sends a pending delete", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_default/memory" });
    await ready();
    const row = (await screen.findByText("O cliente X usa o fuso de Lisboa.")).closest("li") as HTMLElement;
    await user.click(within(row).getByRole("button", { name: "Mais ações da memória" }));
    await user.click(await screen.findByRole("menuitem", { name: "Apagar" }));
    expect(await screen.findByText("Memória apagada.")).toBeTruthy();
    await waitFor(() => expect(document.activeElement?.textContent).toBe("Desfazer"));
    await user.click(screen.getByRole("button", { name: "Desfazer" }));
    expect(await screen.findByText("O cliente X usa o fuso de Lisboa.")).toBeTruthy();
    expect(mock.calls.some((c) => c.method === "memory.delete")).toBe(false);

    const again = screen.getByText("O cliente X usa o fuso de Lisboa.").closest("li") as HTMLElement;
    await user.click(within(again).getByRole("button", { name: "Mais ações da memória" }));
    await user.click(await screen.findByRole("menuitem", { name: "Apagar" }));
    await user.click(await tab("Perfil"));
    await waitFor(() => expect(mock.calls.some((c) => c.method === "memory.delete")).toBe(true));
  });

  it("search starts at 2 letters, ignores accents and marks the terms", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_default/memory" });
    await ready();
    const search = await screen.findByRole("searchbox", { name: "Buscar nas memórias" });
    await user.type(search, "r");
    await new Promise((r) => setTimeout(r, 300));
    expect(mock.calls.some((c) => c.method === "memory.search")).toBe(false);
    await user.type(search, "euniões");
    const mark = await screen.findByText((_, el) => el?.tagName === "MARK" && el.textContent === "Reuniões");
    expect(mark).toBeTruthy();
    expect(await screen.findByText("1 memória encontrada")).toBeTruthy();
    await user.clear(search);
    await user.type(search, "zzz");
    expect(await screen.findByText("Nada encontrado para “zzz”.")).toBeTruthy();
  });

  it("over the budget: warning, “fica de fora” on the ones left out", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_default/profile" });
    await ready();
    await mock.studio.handle("memory.create", { agent_id: "agt_default", body: "x".repeat(900), tier: "core" });
    await user.click(await tab("Memória"));
    await user.click(await screen.findByRole("button", { name: "Mudar limite" }));
    const input = await screen.findByRole("spinbutton", { name: "Limite das essenciais, em tokens" });
    await user.clear(input);
    await user.type(input, "200");
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(await screen.findByText(/As essenciais passam do limite em \d+ tokens/)).toBeTruthy();
    expect(screen.getAllByText(/fica de fora/).length).toBeGreaterThan(0);
  });
});
