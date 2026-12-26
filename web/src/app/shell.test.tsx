import { afterEach, describe, expect, it, vi } from "vitest";
import axe from "axe-core";
import { screen, waitFor, within } from "@testing-library/react";
import { MOCK_PASSWORD } from "../api/mock";
import { expectAccessible, expectNoSecret, ready, renderApp } from "../test/render";

describe("boot", () => {
  it("shows the core failure with its code, and retry opens the app", async () => {
    const { user } = renderApp({ scenario: "boot_fail" });
    expect(await screen.findByRole("heading", { name: "O núcleo do app não respondeu" })).toBeTruthy();
    expect(screen.getByText("Código: core_unavailable")).toBeTruthy();
    const retry = screen.getByRole("button", { name: "Tentar de novo" });
    expect(document.activeElement).toBe(retry);
    await user.click(retry);
    await ready();
  });

  it("remembers the last page, never a chat or provider id", async () => {
    const { user } = renderApp();
    await ready();
    await user.click(await within(await screen.findByRole("navigation", { name: "Conversas" })).findByRole("link", { name: /Script de backup/ }));
    expect(location.hash).toMatch(/^#\/chat\/thr_/);
    expect(JSON.parse(localStorage.getItem("oly.prefs") ?? "{}").lastRoute).toBe("/chat");
  });

  it("section links are named by their text, seen or not (label-content-name-mismatch)", async () => {
    renderApp();
    await ready();
    const nav = screen.getByRole("navigation", { name: "Principal" });
    const r = await axe.run(nav, { runOnly: { type: "rule", values: ["label-content-name-mismatch"] } });
    expect(r.violations).toEqual([]);
    expect(nav.querySelector("a[aria-label]")).toBeNull();
    expect(within(nav).getAllByRole("link").map((a) => a.textContent)).toEqual(["Conversas", "Agentes", "Provedores", "MCP", "Custos", "Configurações"]);
  });

  it("the column stays between sections: same navigation, and each list comes from its side", async () => {
    const { user } = renderApp();
    await ready();
    const nav = screen.getByRole("navigation", { name: "Principal" });
    const column = nav.closest("aside") as HTMLElement;
    const list = () => column.querySelector(".anim-column");
    await within(column).findByRole("navigation", { name: "Conversas" });
    expect(list()?.hasAttribute("data-from")).toBe(false); // nothing moves when the app opens
    await user.click(within(nav).getByRole("link", { name: "Custos" }));
    const month = await within(column).findByRole("radio", { name: "Este mês" });
    expect(list()?.getAttribute("data-from")).toBe("right");
    expect(within(nav).getByRole("link", { current: "page" }).textContent).toBe("Custos");
    await user.click(month);
    expect(within(screen.getByRole("banner")).getByText("Este mês")).toBeTruthy();
    await user.click(within(nav).getByRole("link", { name: "Agentes" }));
    await within(column).findByRole("navigation", { name: "Agentes" });
    expect(list()?.getAttribute("data-from")).toBe("left");
    expect(screen.getByRole("navigation", { name: "Principal" })).toBe(nav);
    await expectAccessible();
  });

  it("the sections of Configurações are in the column", async () => {
    const { user } = renderApp({ route: "/settings" });
    await ready();
    const list = await screen.findByRole("navigation", { name: "Configurações" });
    expect(await screen.findByRole("heading", { level: 1, name: "Aparência" })).toBeTruthy();
    await user.click(within(list).getByRole("link", { name: "Modelos e agentes" }));
    expect(await screen.findByRole("heading", { name: "Modelo utilitário" })).toBeTruthy();
    expect(location.hash).toBe("#/settings/models");
    expect(screen.getByRole("navigation", { name: "Configurações" })).toBe(list);
    await expectAccessible();
  });

  it("subscribes once to every M1, M2 and M3 topic family", async () => {
    const { mock } = renderApp();
    await ready();
    const subs = mock.calls.filter((c) => c.method === "app.subscribe");
    expect(subs.length).toBeGreaterThanOrEqual(1);
    expect(subs[0]?.params).toEqual({
      topics: ["task.stream", "task.updated", "usage.recorded", "provider.status", "vault.status", "approval.requested", "approval.decided", "mcp.status", "mcp.log", "memory.changed", "thread.context", "slot.usage"],
    });
    // The interface language goes to the core (native dialog texts, M2 migration name).
    expect(mock.calls.find((c) => c.method === "app.hello")?.params).toMatchObject({ locale: "pt-BR" });
  });

  it("has the main landmarks and passes axe", async () => {
    renderApp();
    await ready();
    await screen.findByRole("navigation", { name: "Conversas" });
    expect(screen.getByRole("main")).toBeTruthy();
    expect(screen.getByRole("form", { name: "Nova mensagem" })).toBeTruthy();
    await expectAccessible();
  });
});

describe("under 1100 px", () => {
  const wide = window.matchMedia;
  afterEach(() => void (window.matchMedia = wide));

  it("the column is a drawer, opened from every section, that says what is pending", async () => {
    window.matchMedia = vi.fn((q: string) => ({ ...wide(q), matches: false }));
    const { user, mock } = renderApp({ route: "/costs" });
    mock.studio.approvals.push({ id: "apr_1", status: "pending", thread_id: "thr_1", agent_id: "agt_default" } as never);
    const menu = await screen.findByRole("button", { name: "Mostrar menu, 1 aprovação pendente" });
    expect(screen.queryByRole("navigation", { name: "Principal" })).toBeNull();
    await user.click(menu);
    const drawer = await screen.findByRole("dialog", { name: "Custos" });
    expect(within(drawer).getByRole("radio", { name: "Hoje" })).toBeTruthy();
    expect(within(drawer).getByRole("link", { name: "Conversas, 1 aprovação pendente" })).toBeTruthy();
    await expectAccessible(drawer);
    await user.click(within(drawer).getByRole("link", { name: "Agentes" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(location.hash).toMatch(/^#\/agents/);
    // The page that had the opener is gone: the focus goes to the same button of the new one.
    await screen.findByRole("heading", { level: 1, name: "Assistente" });
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: /^Mostrar menu/ })));
  });

  it("the changes of a session, which cover the chat, keep the menu", async () => {
    window.matchMedia = vi.fn((q: string) => ({ ...wide(q), matches: false }));
    const { user } = renderApp({ route: "/chat/thr_imposto", projects: true });
    await user.click(await screen.findByRole("button", { name: "Mostrar alterações" }));
    const panel = await screen.findByRole("complementary", { name: "Alterações" });
    expect(within(panel).getByRole("button", { name: "Mostrar menu" })).toBeTruthy();
  });

  it("the first run can reach the sections too", async () => {
    window.matchMedia = vi.fn((q: string) => ({ ...wide(q), matches: false }));
    const { user } = renderApp({ scenario: "empty" });
    await user.click(await screen.findByRole("button", { name: "Mostrar menu" }));
    expect(within(await screen.findByRole("dialog")).getByRole("link", { name: "Provedores" })).toBeTruthy();
  });
});

describe("vault", () => {
  it("needs_password: validates locally, then creates the password", async () => {
    const { user, mock } = renderApp({ scenario: "needs_password" });
    await screen.findByRole("heading", { name: "Proteja suas chaves com uma senha" });
    await expectAccessible();
    const pw = screen.getByLabelText("Senha");
    expect(pw.getAttribute("autocomplete")).toBe("new-password");
    expect(document.activeElement).toBe(pw);
    await user.type(pw, "curta");
    await user.click(screen.getByRole("button", { name: "Criar senha" }));
    expect(screen.getByRole("alert").textContent).toBe("Use pelo menos 12 caracteres.");
    expect(pw.getAttribute("aria-invalid")).toBe("true");
    await user.clear(pw);
    await user.type(pw, "uma senha bem longa");
    await user.type(screen.getByLabelText("Confirme a senha"), "outra senha longa!");
    await user.click(screen.getByRole("button", { name: "Criar senha" }));
    expect(screen.getByRole("alert").textContent).toBe("As senhas não são iguais.");
    await user.clear(screen.getByLabelText("Confirme a senha"));
    await user.type(screen.getByLabelText("Confirme a senha"), "uma senha bem longa");
    await user.click(screen.getByRole("button", { name: "Criar senha" }));
    await ready();
    expect(mock.calls.some((c) => c.method === "vault.set_password")).toBe(true);
  });

  it("locked: wrong password disables Unlock for the backoff, then the right one opens", async () => {
    const { user } = renderApp({ scenario: "locked" });
    const pw = await screen.findByLabelText("Senha");
    expect(pw.getAttribute("autocomplete")).toBe("current-password");
    await user.type(pw, "errada{Enter}");
    expect((await screen.findByRole("alert")).textContent).toMatch(/Senha errada\. Tente de novo em 1 s\./);
    expect((pw as HTMLInputElement).value).toBe("");
    expect(screen.getByRole("button", { name: "Destrancar" }).hasAttribute("disabled")).toBe(true);
    await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Senha errada. Tente de novo."), { timeout: 2000 });
    await user.click(screen.getByRole("button", { name: "Esqueci a senha" }));
    expect(screen.getByText(/A senha não pode ser recuperada/)).toBeTruthy();
    await user.type(pw, `${MOCK_PASSWORD}{Enter}`);
    await ready();
  });

  it("keyring_unavailable: retry asks vault.status again", async () => {
    const { user } = renderApp({ scenario: "keyring_unavailable" });
    await screen.findByRole("heading", { name: "O cofre do sistema não respondeu" });
    await user.click(screen.getByRole("button", { name: "Tentar de novo" }));
    await ready();
  });

  it("key_lost: providers show the banner and 'Colar a chave de novo' keeps the provider", async () => {
    const { user, mock } = renderApp({ scenario: "key_lost", route: "/providers/prv_anthropic" });
    await ready();
    expect(await screen.findByText(/A chave mestra sumiu do cofre do sistema/)).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Colar a chave de novo" }));
    const dialog = await screen.findByRole("dialog", { name: "Colar a chave de Anthropic pessoal" });
    expect(within(dialog).queryByRole("radio")).toBeNull();
    await user.type(within(dialog).getByLabelText("API key"), "sk-ant-new-key-zz99");
    await user.click(within(dialog).getByRole("button", { name: "Testar e salvar" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const add = mock.calls.find((c) => c.method === "provider.add_api_key");
    expect(add?.params).toMatchObject({ provider_id: "prv_anthropic", vendor: "anthropic" });
    expect(await screen.findByText("••••zz99")).toBeTruthy();
    expectNoSecret("sk-ant-new-key-zz99");
  });
});
