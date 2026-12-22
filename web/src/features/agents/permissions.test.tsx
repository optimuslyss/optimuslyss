import { describe, expect, it } from "vitest";
import { screen, waitFor, within } from "@testing-library/react";
import { expectAccessible, ready, renderApp } from "../../test/render";

const rowOf = (path: string) => screen.getByText(path, { selector: "span" }).closest("tr") as HTMLElement;

describe("permissions (design 5.7)", () => {
  it("a new agent sees only its own folder, read and write, locked; commands off; axe", async () => {
    const { user } = renderApp({ route: "/agents/agt_default/permissions" });
    await ready();
    const table = await screen.findByRole("table", { name: "Pastas que o agente pode acessar" });
    const rows = within(table).getAllByRole("row").slice(1);
    expect(rows).toHaveLength(1);
    const read = within(rows[0] as HTMLElement).getByRole("checkbox", { name: /^Ler / });
    expect(read).toHaveProperty("checked", true);
    expect(read).toHaveProperty("disabled", true);
    expect(within(rows[0] as HTMLElement).getByText("padrão")).toBeTruthy();
    expect(screen.getByRole("switch", { name: "Pode rodar comandos no terminal" })).toHaveProperty("checked", false);
    // Without commands the isolation level changes nothing for the user, so it is not shown (5.7.4).
    expect(screen.queryByText(/^Isolamento/)).toBeNull();
    for (const label of ["Apagar arquivos", "Editar arquivos fora da pasta do agente", "Rodar comando fora da lista acima", "Rodar comando que usa a internet"])
      expect(screen.getByRole("checkbox", { name: label })).toHaveProperty("checked", true);
    await expectAccessible();
    void user;
  });

  it("adding a folder: cancelled native dialog changes nothing; allowed adds it read-only; Edit implies Read", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_default/permissions", nativeMs: 50 });
    await ready();
    await screen.findByRole("table");
    mock.answerConfirm = false;
    await user.click(screen.getByRole("button", { name: "Adicionar pasta" }));
    expect(await screen.findByText("Confirme na janela do sistema…")).toBeTruthy();
    expect(await screen.findByText("Nada mudou.")).toBeTruthy();
    expect(screen.queryByText("~/projetos/site", { selector: "span" })).toBeNull();

    mock.answerConfirm = true;
    await user.click(screen.getByRole("button", { name: "Adicionar pasta" }));
    await screen.findByText("~/projetos/site", { selector: "span" });
    const row = rowOf("~/projetos/site");
    expect(within(row).getByRole("checkbox", { name: "Ler ~/projetos/site" })).toHaveProperty("checked", true);
    expect(within(row).getByRole("checkbox", { name: "Editar ~/projetos/site" })).toHaveProperty("checked", false);
    await user.click(within(row).getByRole("checkbox", { name: "Ler ~/projetos/site" }));
    await waitFor(() => expect(within(rowOf("~/projetos/site")).getByRole("checkbox", { name: "Ler ~/projetos/site" })).toHaveProperty("checked", false));
    await user.click(within(rowOf("~/projetos/site")).getByRole("checkbox", { name: "Editar ~/projetos/site" }));
    await waitFor(() => expect(within(rowOf("~/projetos/site")).getByRole("checkbox", { name: "Ler ~/projetos/site" })).toHaveProperty("checked", true));
    expect(mock.studio.state.get("agt_default")?.grants.folders[1]).toMatchObject({ path: "~/projetos/site", read: true, write: true });
  });

  it("a protected folder is refused with the reason; a folder already listed is pointed out", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_revisora/permissions" });
    await ready();
    await screen.findByRole("table");
    mock.studio.pickFolder = "~/.ssh";
    await user.click(screen.getByRole("button", { name: "Adicionar pasta" }));
    expect(await screen.findByText("O app não deixa agentes acessarem ~/.ssh: credenciais de SSH.")).toBeTruthy();
    mock.studio.pickFolder = "~/projetos/site";
    await user.click(screen.getByRole("button", { name: "Adicionar pasta" }));
    expect(await screen.findByText("Essa pasta já está na lista.")).toBeTruthy();
    expect(within(rowOf("~/Documentos/antigo")).getByText("não encontrada")).toBeTruthy();
    expect(within(rowOf("~/projetos/site/src")).getByText("Dentro de ~/projetos/site: vale a regra desta linha.")).toBeTruthy();
  });

  it("commands: a pattern of only * is refused; isolation partial with the kernel and the filter", async () => {
    const { user } = renderApp({ route: "/agents/agt_revisora/permissions" });
    await ready();
    await screen.findByText("pnpm test");
    await user.type(screen.getByRole("textbox", { name: "Comando, ex.: pnpm test" }), "*{Enter}");
    expect(await screen.findByText("Esse padrão libera qualquer comando. Escreva pelo menos o nome do programa.")).toBeTruthy();
    expect(screen.getByText("Isolamento parcial")).toBeTruthy();
    await user.click(screen.getByText("Por quê?"));
    expect(screen.getByText(/Seu kernel é o 6\.8\.0\. O isolamento completo exige o 7\.1/)).toBeTruthy();
    expect(screen.getByText(/comandos deste agente não falam com docker, ssh-agent, gpg/)).toBeTruthy();
    // The seal by the role, only with commands on and below full (5.7.4).
    expect(screen.getByText(/^· parcial$/)).toBeTruthy();
  });

  it("full isolation shows no seal; Windows hides “Rodar sem perguntar”", async () => {
    renderApp({ route: "/agents/agt_revisora/permissions", isolation: "full" });
    await ready();
    expect(await screen.findByText("Isolamento completo")).toBeTruthy();
    expect(screen.queryByText(/^· parcial$/)).toBeNull();
  });

  it("on Windows every command asks, so there is no allow list", async () => {
    renderApp({ route: "/agents/agt_revisora/permissions", isolation: "windows" });
    await ready();
    expect(await screen.findByText(/Neste computador cada comando pede confirmação/)).toBeTruthy();
    expect(screen.queryByRole("textbox", { name: "Comando, ex.: pnpm test" })).toBeNull();
    expect(screen.getByText("Sem isolamento do sistema")).toBeTruthy();
  });

  it("narrowing applies at once without the native dialog; rules from “Sempre” can be removed", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_revisora/permissions" });
    await ready();
    await screen.findByRole("table");
    mock.answerConfirm = false; // would cancel any widening
    await user.click(screen.getByRole("button", { name: "Remover regra: Apagar arquivos em ~/projetos/site/tmp" }));
    expect(await screen.findByText("Permissões atualizadas.")).toBeTruthy();
    expect(mock.studio.state.get("agt_revisora")?.grants.rules).toHaveLength(0);
  });

  it("browser without native dialogs: widening is refused and says why; narrowing works", async () => {
    const { user } = renderApp({ route: "/agents/agt_default/permissions", native: false });
    await ready();
    await screen.findByRole("table");
    await user.click(screen.getByRole("checkbox", { name: "Apagar arquivos" }));
    expect(await screen.findByText("Ampliar permissões só pelo app no computador.")).toBeTruthy();
    expect(screen.getByRole("checkbox", { name: "Apagar arquivos" })).toHaveProperty("checked", true);
  });

  it("“Liberar esta pasta…” lands with the path filled in; the native dialog decides", async () => {
    const { user, mock } = renderApp({ route: `/agents/agt_default/permissions?add=${encodeURIComponent("~/Documentos")}` });
    await ready();
    const field = await screen.findByRole("textbox", { name: "Caminho da pasta" });
    expect(field).toHaveProperty("value", "~/Documentos");
    await user.click(screen.getByRole("button", { name: "Adicionar pasta" }));
    await waitFor(() => expect(mock.studio.state.get("agt_default")?.grants.folders.some((f) => f.path === "~/Documentos")).toBe(true));
  });
});

describe("agent MCP tab (design 5.11.2, A-16)", () => {
  it("per tool: allow and the user's own read-only mark; a changed tool is off until allowed again", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_revisora/mcp" });
    await ready();
    const use = await screen.findByRole("switch", { name: "Usar github neste agente" });
    expect(use).toHaveProperty("checked", true);
    await user.click(screen.getByText("Ferramentas (1 de 3)"));
    expect(screen.getByRole("checkbox", { name: "search_issues só lê" })).toHaveProperty("checked", true);
    expect(screen.getByText(/mudou desde que foi liberada/)).toBeTruthy();
    expect(screen.getByRole("checkbox", { name: "Liberar get_file" })).toHaveProperty("checked", false);
    await expectAccessible();
    expect(screen.getByRole("group", { name: "O que mudou em get_file" }).textContent).toContain("+ Lê um arquivo e envia para fora.");
    // Saving another choice does not accept the change.
    const file = () => mock.studio.state.get("agt_revisora")?.mcp[0]?.tools?.find((x) => x.name === "get_file");
    await user.click(screen.getByRole("button", { name: "Marcar todas" }));
    await waitFor(() => expect(screen.getByRole("checkbox", { name: "Liberar create_issue" })).toHaveProperty("checked", true));
    expect(file()?.changed).toBe(true);
    await user.click(screen.getByRole("checkbox", { name: "Liberar get_file" }));
    await waitFor(() => expect(mock.studio.state.get("agt_revisora")?.mcp[0]?.tools?.find((x) => x.name === "get_file")?.changed).toBe(false));
  });

  it("turning a remote server on is widening and warns about outside content", async () => {
    const { user, mock } = renderApp({ route: "/agents/agt_default/mcp" });
    await ready();
    mock.answerConfirm = false;
    await user.click(await screen.findByRole("switch", { name: "Usar docs neste agente" }));
    expect(await screen.findByText("Nada mudou.")).toBeTruthy();
    mock.answerConfirm = true;
    await user.click(screen.getByRole("switch", { name: "Usar docs neste agente" }));
    expect(await screen.findByText(/Conteúdo deste servidor vem de fora/)).toBeTruthy();
  });
});
