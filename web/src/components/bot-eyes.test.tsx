import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, within } from "@testing-library/react";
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
      for (let i = 0; i < 1200; i++) {
        fireEvent.pointerMove(window);
        vi.advanceTimersByTime(2000);
        seen.add(eyes.dataset.look);
        expect(eyes.hasAttribute("style")).toBe(false);
      }
      expect(seen.size).toBe(GLANCES + 1); // every direction, and straight ahead
    } finally {
      vi.useRealTimers();
    }
  });

  it("rests after a minute without input, with no timer left, and wakes with the next one", () => {
    vi.useFakeTimers();
    try {
      const { container, unmount } = render(<BotEyes id="generalist" />);
      const eyes = container.querySelector(".bot-eyes") as SVGElement;
      let moves = 0;
      const seen = new MutationObserver(() => {});
      seen.observe(eyes, { attributes: true });
      const moved = () => (moves += seen.takeRecords().length);
      vi.advanceTimersByTime(55_000);
      const awake = moved();
      expect(awake).toBeGreaterThan(0);
      expect(awake).toBeLessThan(40); // one move every 3 to 6 s, and a blink is two changes
      vi.advanceTimersByTime(10_000);
      moved();
      const resting = moves;
      expect(vi.getTimerCount()).toBe(0);
      vi.advanceTimersByTime(600_000);
      expect(moved()).toBe(resting);
      expect(eyes.classList.contains("is-blinking")).toBe(false);
      fireEvent.keyDown(window, { key: "a" });
      vi.advanceTimersByTime(50_000);
      expect(moved()).toBeGreaterThan(resting);
      unmount();
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });
});
