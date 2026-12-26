import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { screen, waitFor, within } from "@testing-library/react";
import { expectAccessible, ready, renderApp } from "../../test/render";
import { middle, readQuery } from "./AuditView";

describe("audit (design 5.9)", () => {
  // The simulated records are minutes and hours old: just after midnight none would be of "today".
  beforeEach(() => void vi.useFakeTimers({ toFake: ["Date"], now: new Date(2026, 11, 22, 18) }));
  afterEach(() => void vi.useRealTimers());

  it("table by day with decision icon + text, unknown action raw; filters go to the URL; axe", async () => {
    const { user } = renderApp({ route: "/settings/audit" });
    await ready();
    const table = await screen.findByRole("table", { name: "Registro de auditoria" });
    expect(within(table).getByRole("rowheader", { name: "Hoje" })).toBeTruthy();
    expect(within(table).getAllByText("Negado pela regra").length).toBeGreaterThan(0);
    expect(within(table).getByText("fs.weird").tagName).toBe("CODE");
    await expectAccessible();
    await user.selectOptions(screen.getByRole("combobox", { name: "Decisão" }), "denied");
    await waitFor(() => expect(location.hash).toBe("#/settings/audit?decision=denied"));
    await waitFor(() => expect(within(screen.getByRole("table")).queryByText("Permitido")).toBeNull());
    await user.selectOptions(screen.getByRole("combobox", { name: "Agente" }), "agt_default");
    await waitFor(() => expect(location.hash).toBe("#/settings/audit?decision=denied&agent=agt_default"));
    expect(await screen.findByText("Nada com esses filtros.")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Limpar filtros" }));
    await waitFor(() => expect(location.hash).toBe("#/settings/audit"));
  });

  it("a row opens its reason, exact time and #seq, and “Liberar esta pasta…” for a denied folder", async () => {
    const { user } = renderApp({ route: "/settings/audit?decision=denied" });
    await ready();
    const toggle = (await screen.findAllByRole("button", { name: /^Detalhes: Ler arquivo/ }))[0] as HTMLElement;
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    await user.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByText("fora das pastas liberadas")).toBeTruthy();
    expect(screen.getByText(/^#\d+$/)).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Liberar esta pasta…" }));
    await waitFor(() => expect(location.hash).toBe(`#/agents/agt_revisora/permissions?add=${encodeURIComponent("~/Documentos")}`));
  });

  it("search waits for 3 letters; integrity on demand, ok and broken; export says how many", async () => {
    const { user, mock } = renderApp({ route: "/settings/audit" });
    await ready();
    await screen.findByRole("table");
    const search = screen.getByRole("searchbox", { name: "Buscar no recurso" });
    await user.type(search, "co");
    await new Promise((r) => setTimeout(r, 400));
    expect(location.hash).toBe("#/settings/audit");
    await user.type(search, "n");
    await waitFor(() => expect(location.hash).toBe("#/settings/audit?text=con"));

    await user.click(screen.getByRole("button", { name: "Verificar integridade" }));
    expect(await screen.findByText(/Registro íntegro: \d+ itens conferidos\./)).toBeTruthy();
    mock.studio.brokenAuditAt = 3;
    await user.click(screen.getByRole("button", { name: "Verificar integridade" }));
    expect(await screen.findByText("O registro foi alterado fora do app a partir do item #3. Os itens depois dele não são confiáveis.")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Exportar…" }));
    expect(await screen.findByText(/^Exportado \d+ registros\.$/)).toBeTruthy();
  });

  it("the agent's Activity tab shows only that agent and hides the agent filter", async () => {
    renderApp({ route: "/agents/agt_revisora/activity?period=all" });
    await ready();
    const table = await screen.findByRole("table", { name: "Registro de auditoria" });
    expect(screen.queryByRole("combobox", { name: "Agente" })).toBeNull();
    const who = within(table)
      .getAllByRole("row")
      .map((r) => r.querySelectorAll("td")[1]?.textContent)
      .filter(Boolean);
    expect(new Set(who)).toEqual(new Set(["Revisora", "você"]));
  });

  it("filters read from the URL fall back to defaults; long paths are cut in the middle", () => {
    expect(readQuery("decision=nope&period=x")).toEqual({ period: "7d", decision: "all", kind: "", agent: "", text: "" });
    expect(middle("~/projetos/um/caminho/muito/longo/que/nao/cabe/na/coluna/componentes", 24)).toBe("~/projetos/u…componentes");
  });
});

describe("settings (design 5.13)", () => {
  it("utility model: choose and clear, announced; audit retention", async () => {
    const { user, mock } = renderApp({ route: "/settings/models" });
    await ready();
    await screen.findByRole("heading", { name: "Modelo utilitário" });
    await user.click(await screen.findByRole("button", { name: /^Modelo: Sem modelo/ }));
    await user.click(await screen.findByRole("option", { name: /Claude Haiku 4\.5/ }));
    expect(await screen.findByText("Modelo utilitário salvo.")).toBeTruthy();
    expect(mock.studio.settings.utility_model).toEqual({ provider_id: "prv_anthropic", model_id: "claude-haiku-4-5" });
    await user.click(screen.getByRole("button", { name: "Não usar modelo utilitário" }));
    await waitFor(() => expect(mock.studio.settings.utility_model).toBeNull());

    await user.click(screen.getByRole("link", { name: "Auditoria" }));
    await user.selectOptions(await screen.findByRole("combobox", { name: "Guardar por" }), "90");
    await waitFor(() => expect(mock.studio.settings.audit_retention_days).toBe(90));
  });
});

describe("costs (issue #34)", () => {
  it("a day that cost nothing has no bar before “US$ 0,00”", async () => {
    const { user } = renderApp({ route: "/costs" });
    await ready();
    await user.click(await screen.findByRole("radio", { name: "7 dias" }));
    const byDay = (await screen.findByRole("heading", { name: "Por dia" })).closest("section") as HTMLElement;
    await waitFor(() => expect(within(byDay).getAllByText("US$ 0,00").length).toBeGreaterThan(0));
    for (const cell of within(byDay).getAllByText("US$ 0,00")) expect(cell.closest("td")?.querySelector("[data-cost-bar]")).toBeNull();
    expect(byDay.querySelectorAll("[data-cost-bar]").length).toBeGreaterThan(0);
  });
});
