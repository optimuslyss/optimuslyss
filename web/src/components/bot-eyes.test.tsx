import { describe, expect, it } from "vitest";
import { screen, within } from "@testing-library/react";
import { PRESETS } from "../lib/avatars";
import { ready, renderApp } from "../test/render";
import { FACES } from "./bot-eyes";

describe("bot eyes", () => {
  it("every built-in avatar has a face of its own", () => {
    expect(Object.keys(FACES).sort()).toEqual(PRESETS.map((p) => p.id).sort());
  });

  it("the eyes follow the bot's state: archived ones sleep", async () => {
    const { user } = renderApp({ route: "/agents" });
    await ready();
    const list = await screen.findByRole("navigation", { name: "Agentes" });
    const eyes = async (name: RegExp) => (await within(list).findByRole("link", { name })).querySelector(".bot-eyes")?.getAttribute("data-mood");
    expect(await eyes(/Assistente/)).toBe("idle");
    await user.click(within(list).getByText(/Arquivados/));
    expect(await eyes(/Ágata/)).toBe("asleep");
  });
});
