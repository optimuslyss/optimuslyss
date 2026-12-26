import { describe, expect, it } from "vitest";
import { screen, waitFor, within } from "@testing-library/react";
import { expectAccessible, ready, renderApp } from "../../test/render";
import { periodRange } from "./CostsPage";

describe("costs", () => {
  it("never sums unknown cost as zero, marks local and dates the price table", async () => {
    renderApp({ route: "/costs" });
    await ready();
    const summary = await screen.findByText("Custo estimado");
    const tile = summary.closest("div") as HTMLElement;
    expect(within(tile).getByText("+ custo desconhecido de 1 modelo")).toBeTruthy();
    const byModel = screen.getByRole("heading", { name: "Por modelo" }).closest("section") as HTMLElement;
    expect(within(byModel).getAllByText("local").length).toBeGreaterThan(0);
    expect(within(byModel).getByText("Custo desconhecido")).toBeTruthy();
    expect(within(byModel).getByText(/x\/preview-model não tem preço no catálogo de 10\/12\/2026\./)).toBeTruthy();
    expect(screen.getByText(/Estimativa pela tabela de preços do catálogo de 10\/12\/2026; quem cobra é o provedor\./)).toBeTruthy();
    await expectAccessible();
  });

  it("30 days spans two price tables and says so", async () => {
    const { user } = renderApp({ route: "/costs" });
    await ready();
    await user.click(await screen.findByRole("radio", { name: "30 dias" }));
    expect(await screen.findByText(/catálogos 2026.12.01, 2026.12.10/)).toBeTruthy();
  });

  it("empty period and never used", async () => {
    renderApp({ route: "/costs", scenario: "empty" });
    await ready();
    expect(await screen.findByText("O custo de cada resposta aparece aqui, por dia e por modelo.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Abrir conversas" })).toBeTruthy();
  });

  it("refreshes when a reply records usage", async () => {
    const { mock } = renderApp({ route: "/costs" });
    await ready();
    await screen.findByText("Por dia");
    const before = mock.calls.filter((c) => c.method === "usage.summary").length;
    mock.emit("usage.recorded", {
      kind: "usage_recorded",
      id: "u",
      at: new Date().toISOString(),
      model: { provider_id: "prv_anthropic", model_id: "claude-sonnet-4-5" },
      billing: "metered",
      usage: { input: 1, output: 1, cache_read: 0, cache_write: 0, reasoning: 0 },
      duration_ms: 1,
      est_cost_musd: 18,
      price_version: "2026.12.10",
    });
    await waitFor(() => expect(mock.calls.filter((c) => c.method === "usage.summary").length).toBeGreaterThan(before), { timeout: 3000 });
  });

  it("periods are local calendar days", () => {
    const now = new Date(2026, 11, 16, 23, 30);
    expect(periodRange("today", now)).toEqual({ from: "2026-12-16", to: "2026-12-16" });
    expect(periodRange("7d", now)).toEqual({ from: "2026-12-10", to: "2026-12-16" });
    expect(periodRange("month", now)).toEqual({ from: "2026-12-01", to: "2026-12-16" });
  });
});

describe("settings", () => {
  it("theme and language apply at once and are announced", async () => {
    const { user } = renderApp({ route: "/settings" });
    await ready();
    await user.click(await screen.findByRole("radio", { name: "Escuro" }));
    expect(document.documentElement.classList.contains("dark")).toBe(true);
    await user.click(within(screen.getByRole("group", { name: "Tema escuro" })).getByRole("radio", { name: "Noite" }));
    expect(document.documentElement.dataset.theme).toBe("noite");
    expect(await screen.findByText("Salvo")).toBeTruthy();
    await user.selectOptions(screen.getByLabelText("Idioma"), "en");
    expect(document.documentElement.lang).toBe("en");
    expect(await screen.findByRole("heading", { level: 1, name: "Appearance" })).toBeTruthy();
    expect(screen.getByRole("link", { name: "Chats" })).toBeTruthy();
    expect(document.title).toBe("Settings · Optimuslyss");
    await expectAccessible();
    await user.click(screen.getByRole("link", { name: "Models and agents" }));
    expect(await screen.findByText(/Version 2026.12.10/)).toBeTruthy();
    await expectAccessible();
  });
});
