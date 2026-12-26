import { describe, expect, it } from "vitest";
import { act, screen, waitFor, within } from "@testing-library/react";
import { setPrefs } from "../../lib/prefs";
import { expectAccessible, ready, renderApp } from "../../test/render";
import { parseDiff, visible } from "./diff";

const list = () => screen.findByRole("navigation", { name: "Conversas" });

/** The app with demo projects, on the Projects side of the list. */
async function open(route = "/chat") {
  const app = renderApp({ projects: true, route });
  setPrefs({ listMode: "projects" });
  await ready();
  const nav = await list();
  await within(nav).findByRole("button", { name: "loja-web" });
  return { ...app, nav };
}

describe("the two sides of the list (design M3 5.1)", () => {
  it("a model's session is only in Projects; a bot's is in both, with its project", async () => {
    const { user, nav } = await open();
    expect(within(nav).getByRole("link", { name: /Corrigir imposto no desconto.*corrigir-imposto.*Claude Sonnet 4.5/ })).toBeTruthy();
    expect(within(nav).getByRole("link", { name: /Rever o cofre de chaves.*Revisora/ })).toBeTruthy();
    expect(within(nav).queryByRole("link", { name: /Plano de testes/ })).toBeNull();
    await expectAccessible(nav);
    await user.click(within(nav).getByRole("radio", { name: /^Bots/ }));
    expect(within(nav).getByRole("link", { name: /Rever o cofre de chaves.*loja-web.*revisar-cofre/ })).toBeTruthy();
    expect(within(nav).getByRole("link", { name: /Plano de testes/ })).toBeTruthy();
    expect(within(nav).queryByRole("link", { name: /Corrigir imposto/ })).toBeNull();
    expect(within(nav).getByRole("button", { name: /Revisão.*loja-web/ })).toBeTruthy(); // the group
  });

  it("with no project, says what one is for and adds it from the system's picker", async () => {
    const { user, mock } = renderApp();
    setPrefs({ listMode: "projects" });
    await ready();
    const nav = await list();
    await user.click(await within(nav).findByRole("button", { name: "Adicionar projeto", description: "" }).catch(() => within(nav).getAllByRole("button", { name: "Adicionar projeto" })[0] as HTMLElement));
    const dialog = await screen.findByRole("dialog", { name: "Adicionar projeto" });
    expect(within(dialog).getByRole("button", { name: "Adicionar" })).toHaveProperty("disabled", true);
    await user.click(within(dialog).getByRole("button", { name: "Escolher pasta…" }));
    await waitFor(() => expect(within(dialog).getByLabelText("Nome")).toHaveProperty("value", "site"));
    await expectAccessible(dialog);
    await user.click(within(dialog).getByRole("button", { name: "Adicionar" }));
    // Straight on to its first session.
    expect(await screen.findByRole("dialog", { name: "Nova sessão em site" })).toBeTruthy();
    expect(mock.projects.projects.map((p) => p.root_path)).toEqual(["~/projetos/site"]);
  });
});

describe("a new session (5.2)", () => {
  it("makes a worktree with the model chosen, and the composer is ready to send", async () => {
    const { user, mock, nav } = await open();
    await user.click(within(nav).getByRole("button", { name: "Nova sessão em loja-web" }));
    const dialog = await screen.findByRole("dialog", { name: "Nova sessão em loja-web" });
    const create = within(dialog).getByRole("button", { name: "Criar sessão" });
    await user.type(await within(dialog).findByLabelText("Branch"), "main");
    await expectAccessible(dialog);
    await user.click(create);
    expect(await within(dialog).findByText("Já existe um branch chamado main. Escolha outro nome.")).toBeTruthy();
    await user.clear(within(dialog).getByLabelText("Branch"));
    expect(create).toHaveProperty("disabled", true);
    await user.type(within(dialog).getByLabelText("Branch"), "nova tela");
    await user.selectOptions(within(dialog).getByLabelText("A partir de"), "develop");
    await user.click(create);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(mock.calls.filter((c) => c.method === "session.create").at(-1)?.params).toMatchObject({ place: { kind: "new", branch: "nova-tela", base: "develop" }, who: { kind: "model" } });
    expect(await screen.findByRole("heading", { level: 1, name: "nova-tela" })).toBeTruthy();
    await user.type(await screen.findByRole("textbox", { name: "Mensagem" }), "Crie a tela{Enter}");
    await waitFor(() => expect(mock.calls.some((c) => c.method === "chat.send")).toBe(true));
    expect(await within(nav).findByRole("link", { name: /Crie a tela|nova-tela/ })).toBeTruthy();
  });

  it("a folder without git offers no worktree and says why; a bot with commands off is said not to commit", async () => {
    const { user, nav } = await open();
    await user.click(within(nav).getByRole("button", { name: "Nova sessão em Anotações" }));
    const dialog = await screen.findByRole("dialog", { name: "Nova sessão em Anotações" });
    expect(await within(dialog).findByText(/Esta pasta não usa git/)).toBeTruthy();
    expect(within(dialog).queryByLabelText("Branch")).toBeNull();
    expect(within(dialog).getByRole("checkbox", { name: /Pode rodar comandos e fazer commit/ })).toHaveProperty("checked", true);
    await user.click(within(dialog).getByRole("radio", { name: "Bot" }));
    expect(await within(dialog).findByText(/não pode rodar comandos, então não faz commit/)).toBeTruthy();
    await user.click(within(dialog).getByRole("radio", { name: "Grupo" }));
    expect(within(dialog).getByText(/ainda não tem um grupo/)).toBeTruthy();
    expect(within(dialog).getByRole("button", { name: "Criar sessão" })).toHaveProperty("disabled", true);
  });

  it("the owner's no in the native dialog changes nothing", async () => {
    const { user, mock, nav } = await open();
    mock.answerConfirm = false;
    await user.click(within(nav).getByRole("button", { name: "Nova sessão em Anotações" }));
    const dialog = await screen.findByRole("dialog", { name: "Nova sessão em Anotações" });
    await within(dialog).findByText(/Esta pasta não usa git/);
    const before = location.hash;
    await user.click(within(dialog).getByRole("button", { name: "Criar sessão" }));
    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Criar sessão" })).toHaveProperty("disabled", false));
    expect(within(dialog).queryByRole("alert")).toBeNull();
    expect(location.hash).toBe(before);
  });
});

describe("changes and the pull request (5.4, 5.6)", () => {
  it("lists files, opens a diff under one, and says what is not committed", async () => {
    const { user } = await open("/chat/thr_imposto");
    // Under 1400 px the panel covers the chat: a session opens on its chat, the panel on request.
    const show = await screen.findByRole("button", { name: "Mostrar alterações", pressed: false });
    expect(screen.queryByRole("complementary", { name: "Alterações" })).toBeNull();
    await user.click(show);
    const panel = await screen.findByRole("complementary", { name: "Alterações" });
    const file = await within(panel).findByRole("button", { name: /alterado:.*total\.ts/ });
    expect(within(panel).getByText(/1 arquivo sem commit/)).toBeTruthy();
    await user.click(file);
    expect(await within(panel).findByText("const gross = addVat(net, region);", { exact: false })).toBeTruthy();
    await user.click(within(panel).getByRole("button", { name: /novo:.*recibo\.png/ }));
    expect(await within(panel).findByText("Arquivo binário.")).toBeTruthy();
    await expectAccessible(panel);
    await user.click(within(panel).getByRole("button", { name: "Voltar à conversa" }));
    expect(screen.queryByRole("complementary", { name: "Alterações" })).toBeNull();
    // Another session, and back: on the chat again.
    await user.click(screen.getByRole("button", { name: "Mostrar alterações" }));
    await screen.findByRole("complementary", { name: "Alterações" });
    act(() => void (location.hash = "#/chat/thr_cofre"));
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Alterações" })).toBeNull());
    act(() => void (location.hash = "#/chat/thr_imposto"));
    expect(await screen.findByRole("button", { name: "Mostrar alterações", pressed: false })).toBeTruthy();
  });

  it("Finalizar opens the pull request once, then sends commits to it", async () => {
    const { user, mock } = await open("/chat/thr_imposto");
    mock.projects.finishError = "gh_logged_out";
    await user.click(await screen.findByRole("button", { name: "Finalizar" }));
    const dialog = await screen.findByRole("dialog", { name: "Abrir Pull Request" });
    expect(await within(dialog).findByLabelText("Título")).toHaveProperty("value", "Corrigir imposto no desconto");
    expect(within(dialog).getByLabelText("Descrição")).toHaveProperty("value", "- fix(checkout): add VAT before the discount");
    expect(within(dialog).getByText(/1 arquivo sem commit não vai/)).toBeTruthy();
    await expectAccessible(dialog);
    await user.click(within(dialog).getByRole("button", { name: "Enviar e abrir PR" }));
    expect(await within(dialog).findByText(/Rode gh auth login num terminal/)).toBeTruthy();
    mock.projects.finishError = undefined;
    await user.click(within(dialog).getByRole("button", { name: "Enviar e abrir PR" }));
    expect(await screen.findByText("Pull Request #42 aberto.")).toBeTruthy();
    expect(screen.getByRole("link", { name: /PR #42/ })).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Enviar commits" }));
    await user.click(await within(await screen.findByRole("dialog", { name: "Enviar commits" })).findByRole("button", { name: "Enviar" }));
    expect(await screen.findByText("Commits enviados para o PR #42.")).toBeTruthy();
  });

  it("with no commit there is nothing to send", async () => {
    const { user } = await open("/chat/thr_cofre");
    await user.click(await screen.findByRole("button", { name: "Finalizar" }));
    const dialog = await screen.findByRole("dialog", { name: "Abrir Pull Request" });
    expect(await within(dialog).findByText(/Peça ao agente para fazer o commit/)).toBeTruthy();
    expect(within(dialog).getByRole("button", { name: "Enviar e abrir PR" })).toHaveProperty("disabled", true);
  });
});

describe("deleting and settings (5.3, 5.5)", () => {
  it("keeps the worktree unless asked, and asks again when it holds work", async () => {
    const { user, mock, nav } = await open();
    within(nav).getByRole("link", { name: /Corrigir imposto/ }).focus();
    await user.keyboard("{Delete}");
    const dialog = await screen.findByRole("alertdialog", { name: /Corrigir imposto/ });
    const folder = within(dialog).getByRole("checkbox", { name: /Remover também a pasta do worktree/ });
    expect(folder).toHaveProperty("checked", false);
    await user.click(folder);
    await user.click(within(dialog).getByRole("button", { name: "Excluir" }));
    expect((await within(dialog).findByRole("alert")).textContent).toMatch(/1 arquivo\(s\) sem commit/);
    expect(mock.projects.folders.size).toBe(2);
    await user.click(within(dialog).getByRole("button", { name: "Descartar e excluir" }));
    await waitFor(() => expect(within(nav).queryByRole("link", { name: /Corrigir imposto/ })).toBeNull());
    expect(mock.calls.filter((c) => c.method === "workspace.remove").map((c) => (c.params as { discard: boolean }).discard)).toEqual([false, true]);
  });

  it("settings: trust, bots, the group and archiving", async () => {
    const { user, mock, nav } = await open();
    await user.click(within(nav).getByRole("button", { name: "Configurações de loja-web" }));
    const dialog = await screen.findByRole("dialog", { name: "Configurações do projeto" });
    await user.click(await within(dialog).findByRole("checkbox", { name: /Confio neste projeto/ }));
    expect(within(dialog).getByLabelText("Coordenador")).toHaveProperty("value", "agt_default");
    expect(within(dialog).getByRole("button", { name: "Remover o worktree corrigir-imposto" })).toBeTruthy();
    await expectAccessible(dialog);
    // A group with no member cannot be saved.
    const crew = within(within(dialog).getByRole("group", { name: "Membros" }));
    await user.click(crew.getByRole("checkbox", { name: "Revisora" }));
    expect(within(dialog).getByRole("button", { name: "Salvar" })).toHaveProperty("disabled", true);
    await user.click(crew.getByRole("checkbox", { name: "Revisora" }));
    await user.click(within(dialog).getByRole("button", { name: "Salvar" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(mock.projects.access.get("prj_site")?.trusted).toBe(true);
    await user.click(within(nav).getByRole("button", { name: "Configurações de loja-web" }));
    await user.click(await screen.findByRole("button", { name: "Arquivar projeto" }));
    await waitFor(() => expect(within(nav).queryByRole("button", { name: "loja-web" })).toBeNull());
    expect(within(nav).getByText("Arquivados (1)")).toBeTruthy();
  });
});

describe("diff text", () => {
  it("numbers each side and shows hidden characters", () => {
    const d = parseDiff("@@ -3,2 +3,3 @@ fn main\n a\n-b\n+c\n+d\n\\ No newline at end of file\n");
    expect(d.map((l) => [l.kind, l.line])).toEqual([["hunk", undefined], ["same", 3], ["del", 4], ["add", 4], ["add", 5]]);
    expect(visible("a\tb\u202Ec\u0007")).toBe("a\tb⟨U+202E⟩c⟨U+0007⟩");
  });
});
