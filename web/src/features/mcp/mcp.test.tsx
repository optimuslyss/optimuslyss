import { describe, expect, it } from "vitest";
import { screen, waitFor, within } from "@testing-library/react";
import { expectAccessible, expectNoSecret, ready, renderApp } from "../../test/render";
import { urlProblem } from "./McpServerDialog";

async function openAdd(user: ReturnType<typeof renderApp>["user"]) {
  await user.click(await screen.findByRole("button", { name: "Adicionar servidor" }));
  return screen.findByRole("dialog", { name: "Adicionar servidor MCP" });
}

describe("MCP servers (design 5.11)", () => {
  it("detail: status, config with secrets by name only, agents, tools as plain text in full, log; axe", async () => {
    renderApp({ route: "/mcp/mcp_github" });
    await ready();
    expect(await screen.findByRole("heading", { level: 1, name: "github" })).toBeTruthy();
    expect(screen.getAllByText("Parado").length).toBeGreaterThan(0);
    expect(screen.getByText(/GITHUB_TOKEN=••••a1b2/)).toBeTruthy();
    expect(screen.getByText(/O pacote não tem versão fixa/)).toBeTruthy();
    expect(screen.getByRole("link", { name: "Revisora" })).toBeTruthy();
    const desc = await screen.findByText(/^\*\*Lê\*\* um arquivo <b>do repositório<\/b>/);
    expect(desc.textContent?.endsWith("x".repeat(260))).toBe(true);
    expect(screen.getByText("⚠ escreve")).toBeTruthy();
    const log = screen.getByRole("log", { name: "Log de github" });
    expect(log.getAttribute("aria-live")).toBe("off");
    expect(log.getAttribute("tabindex")).toBe("0");
    await expectAccessible();
  });

  it("add a local server with a secret: native dialog, running with tools, log says started; the secret is nowhere after", async () => {
    const { user, mock } = renderApp({ route: "/mcp" });
    await ready();
    const dialog = await openAdd(user);
    await user.type(within(dialog).getByRole("textbox", { name: "Nome" }), "fs");
    await user.type(within(dialog).getByRole("textbox", { name: "Comando" }), "npx");
    await user.type(within(dialog).getByRole("textbox", { name: "Argumentos, um por linha" }), "-y{Enter}@scope/server-fs@1.2.3");
    await user.click(within(dialog).getByRole("button", { name: "Adicionar variável" }));
    await user.type(within(dialog).getByRole("textbox", { name: "Nome da variável" }), "API_TOKEN");
    const secret = "sk-mcp-0123456789abcdefWXYZ";
    const value = within(dialog).getByLabelText("Valor de API_TOKEN");
    expect(value.getAttribute("type")).toBe("password");
    await user.type(value, secret);
    await user.click(within(dialog).getByRole("button", { name: "Mostrar" }));
    expect(within(dialog).getByRole("button", { name: "Mostrar" }).getAttribute("aria-pressed")).toBe("true");
    expect(within(dialog).getByText(/Este programa vai rodar no seu computador/)).toBeTruthy();
    await expectAccessible(dialog);
    await user.click(within(dialog).getByRole("button", { name: "Salvar e iniciar" }));
    expect(await screen.findByRole("heading", { level: 1, name: "fs" })).toBeTruthy();
    expect((await screen.findAllByText("Rodando · 1 ferramentas")).length).toBeGreaterThan(0);
    expect(await within(screen.getByRole("log")).findByText(/iniciado \(pid 48211\)/)).toBeTruthy();
    expect((mock.calls.find((c) => c.method === "mcp.add")?.params as { args: string[] }).args).toEqual(["-y", "@scope/server-fs@1.2.3"]);
    expect(screen.getByText(/API_TOKEN=••••WXYZ/)).toBeTruthy();
    expectNoSecret(secret);
  });

  it("errors: a missing command shows the text and the last server line is in the banner when there is one", async () => {
    const { user } = renderApp({ route: "/mcp" });
    await ready();
    const dialog = await openAdd(user);
    await user.type(within(dialog).getByRole("textbox", { name: "Nome" }), "broken");
    await user.type(within(dialog).getByRole("textbox", { name: "Comando" }), "nao-existe");
    await user.click(within(dialog).getByRole("button", { name: "Salvar e iniciar" }));
    expect(await screen.findByText(/O comando “nao-existe” não foi encontrado/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Iniciar de novo" })).toBeTruthy();
  });

  it("an exit at start shows the code and the server's last line", async () => {
    const { user } = renderApp({ route: "/mcp" });
    await ready();
    const dialog = await openAdd(user);
    await user.type(within(dialog).getByRole("textbox", { name: "Nome" }), "sai");
    await user.type(within(dialog).getByRole("textbox", { name: "Comando" }), "exit");
    await user.click(within(dialog).getByRole("button", { name: "Salvar e iniciar" }));
    expect(await screen.findByText(/O servidor fechou logo depois de iniciar \(código 1\)/)).toBeTruthy();
    expect(screen.getByText("Última mensagem do servidor:")).toBeTruthy();
  });

  it("remote: http to another host is blocked before sending; a host that is down saves nothing", async () => {
    const { user, mock } = renderApp({ route: "/mcp" });
    await ready();
    const dialog = await openAdd(user);
    await user.click(within(dialog).getByRole("radio", { name: "Remoto (URL)" }));
    await user.type(within(dialog).getByRole("textbox", { name: "Nome" }), "remote");
    const url = within(dialog).getByRole("textbox", { name: "URL do servidor" });
    await user.type(url, "http://example.com/mcp");
    await user.click(within(dialog).getByRole("button", { name: "Testar e salvar" }));
    expect(within(dialog).getByText(/Use https:\/\/ para servidores fora deste computador/)).toBeTruthy();
    expect(mock.calls.some((c) => c.method === "mcp.add")).toBe(false);
    await user.clear(url);
    await user.type(url, "https://down.example.com/mcp");
    await user.click(within(dialog).getByRole("button", { name: "Testar e salvar" }));
    expect(await within(dialog).findByText("Nada foi salvo.")).toBeTruthy();
    expect(mock.studio.servers.some((s) => s.name === "remote")).toBe(false);
  });

  it("http only on loopback is accepted", () => {
    expect(urlProblem("http://localhost:8080/mcp")).toBeUndefined();
    expect(urlProblem("http://127.0.0.1/mcp")).toBeUndefined();
    expect(urlProblem("http://example.com/mcp")).toBe("insecure");
    expect(urlProblem("https://example.com/mcp")).toBeUndefined();
    expect(urlProblem("ftp://x")).toBe("invalid");
  });

  it("log: only errors, pause freezes the view, copy copies what is shown", async () => {
    const { user } = renderApp({ route: "/mcp/mcp_github" });
    await ready();
    await user.click(await screen.findByRole("button", { name: "Iniciar" }));
    const log = screen.getByRole("log");
    await within(log).findByText(/MCP Server running on stdio/);
    await user.click(screen.getByRole("checkbox", { name: "Só erros" }));
    expect(within(log).queryByText(/iniciado/)).toBeNull();
    await user.click(screen.getByRole("button", { name: "Copiar" }));
    expect(await navigator.clipboard.readText()).toContain("stderr: github MCP Server running on stdio");
    await user.click(screen.getByRole("button", { name: "Pausar" }));
    expect(screen.getByRole("button", { name: "Continuar" }).getAttribute("aria-pressed")).toBe("true");
  });

  it("remove asks with the agents that use it", async () => {
    const { user, mock } = renderApp({ route: "/mcp/mcp_github" });
    await ready();
    await user.click(await screen.findByRole("button", { name: "Mais ações: github" }));
    await user.click(await screen.findByRole("menuitem", { name: "Remover servidor" }));
    const ask = await screen.findByRole("alertdialog", { name: "Remover github?" });
    expect(within(ask).getByText(/desligado de 1 agente: Revisora/)).toBeTruthy();
    await user.click(within(ask).getByRole("button", { name: "Remover" }));
    await waitFor(() => expect(mock.studio.servers.some((s) => s.id === "mcp_github")).toBe(false));
  });
});
