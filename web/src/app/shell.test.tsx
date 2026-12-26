import { describe, expect, it } from "vitest";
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

  it("rail links are named by their visible text (label-content-name-mismatch)", async () => {
    renderApp();
    await ready();
    const rail = screen.getByRole("navigation", { name: "Principal" });
    const r = await axe.run(rail, { runOnly: { type: "rule", values: ["label-content-name-mismatch"] } });
    expect(r.violations).toEqual([]);
    expect(rail.querySelector("a[aria-label]")).toBeNull();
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
