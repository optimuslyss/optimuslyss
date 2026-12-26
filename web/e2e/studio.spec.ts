import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";

/**
 * The agent studio against the real core (design §13, the ★ items a server can run: it has
 * no native dialog, so widening flows stay in the Vitest suite with the simulated core).
 */

const PASSWORD = "e2e senha comprida 2026";

async function openApp(page: Page) {
  await page.goto("/");
  const rail = page.getByRole("navigation", { name: "Principal" });
  const create = page.getByRole("heading", { name: "Proteja suas chaves com uma senha" });
  const unlock = page.getByRole("heading", { name: "Digite a senha do Optimuslyss" });
  await expect(rail.or(create).or(unlock)).toBeVisible({ timeout: 20_000 });
  if (await create.isVisible()) {
    await page.getByLabel("Senha", { exact: true }).fill(PASSWORD);
    await page.getByLabel("Confirme a senha").fill(PASSWORD);
    await page.getByRole("button", { name: "Criar senha" }).click();
  } else if (await unlock.isVisible()) {
    await page.getByLabel("Senha", { exact: true }).fill(PASSWORD);
    await page.getByRole("button", { name: "Destrancar" }).click();
  }
  await expect(rail).toBeVisible();
}

/** The open agent's id, from the URL (`#/agents/<id>/<tab>`). */
async function agentId(page: Page) {
  await expect(page).toHaveURL(/#\/agents\/agt_[^/]+/);
  return /#\/agents\/(agt_[^/?]+)/.exec(page.url())?.[1] ?? "";
}

test("studio: migration, a new agent's own folder, instructions edited outside, private memories", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await openApp(page);
  await page.getByRole("link", { name: "Agentes" }).click();

  // The M1 default agent became the Assistente (design §13, migration ★).
  await expect(page.getByRole("heading", { level: 1, name: "Assistente" })).toBeVisible();

  // A new agent: it lands in Instruções.
  await page.getByRole("button", { name: "Novo agente" }).click();
  const dialog = page.getByRole("dialog", { name: "Novo agente" });
  await dialog.getByRole("textbox", { name: /Nome/ }).fill("Pesquisadora");
  await dialog.getByRole("button", { name: "Criar" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Pesquisadora" })).toBeVisible();
  const id = await agentId(page);

  // Only its own folder, locked; commands off (★).
  await page.getByRole("tab", { name: /^Permissões/ }).click();
  const table = page.getByRole("table", { name: "Pastas que o agente pode acessar" });
  await expect(table.getByRole("row")).toHaveCount(2);
  await expect(table.getByText("padrão")).toBeVisible();
  await expect(page.getByRole("switch", { name: "Pode rodar comandos no terminal" })).not.toBeChecked();

  // Instructions saved, then changed outside the app (★, A-04).
  await page.getByRole("tab", { name: /^Instruções/ }).click();
  const editor = page.getByRole("textbox", { name: "Instruções (AGENTS.md)" });
  const outline = page.getByRole("button", { name: "Começar com um roteiro" });
  // `isVisible` does not wait: let the tab settle on one of the two first.
  await expect(editor.or(outline)).toBeVisible();
  if (await outline.isVisible()) await outline.click();
  await editor.fill("Responda sempre em tópicos.\n");
  await page.getByRole("button", { name: "Salvar" }).click();
  await expect(page.getByText("Instruções salvas.")).toBeVisible();
  const dataDir = process.env.OLY_E2E_DATA_DIR ?? "";
  writeFileSync(join(dataDir, "agents", id.replace(/^agt_/, ""), "AGENTS.md"), "# Mudado por fora\n");
  await page.getByRole("tab", { name: /^Perfil/ }).click();
  await page.getByRole("tab", { name: /^Instruções/ }).click();
  await expect(page.getByText(/O AGENTS.md mudou fora do app/)).toBeVisible();

  // A memory of this agent is not found from another agent (★).
  await page.getByRole("tab", { name: /^Memória/ }).click();
  await page.getByRole("button", { name: "Nova memória" }).click();
  await page.getByRole("textbox", { name: "Texto da memória" }).fill("Gosta de café coado.");
  await page.getByRole("button", { name: "Salvar" }).click();
  await expect(page.getByText("Gosta de café coado.")).toBeVisible();
  await page.goto("/#/agents/agt_default/memory");
  await expect(page.getByText("Só Assistente lê estas memórias. Outros agentes não.")).toBeVisible();
  await page.getByRole("searchbox", { name: "Buscar nas memórias" }).fill("café");
  await expect(page.getByText(/Nada encontrado para/)).toBeVisible();
  await expect(page.getByText("Gosta de café coado.")).toHaveCount(0);
});
