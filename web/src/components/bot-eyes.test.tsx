import { describe, expect, it, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import { PRESETS } from "../lib/avatars";
import { ready, renderApp } from "../test/render";
import { BotEyes, FACES, GLANCES } from "./bot-eyes";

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

  it("glances with an attribute, never with inline style (it makes WebKitGTK grow)", () => {
    vi.useFakeTimers();
    try {
      const eyes = render(<BotEyes id="generalist" />).container.querySelector(".bot-eyes") as SVGElement;
      const seen = new Set<string | undefined>();
      for (let i = 0; i < 400; i++) {
        vi.advanceTimersByTime(2000);
        seen.add(eyes.dataset.look);
        expect(eyes.hasAttribute("style")).toBe(false);
      }
      expect(seen.size).toBe(GLANCES + 1); // every direction, and straight ahead
    } finally {
      vi.useRealTimers();
    }
  });
});
