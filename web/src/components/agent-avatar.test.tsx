import { afterEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, screen, within } from "@testing-library/react";
import { paint } from "../lib/paint";
import { ready, renderApp } from "../test/render";

/** jsdom has no canvas: a context that records what is painted. */
function fakeCanvas() {
  const fills: string[] = [];
  const ctx = {
    set fillStyle(v: unknown) {
      if (typeof v === "string") fills.push(v);
    },
    drawImage() {},
    fillRect() {},
    createRadialGradient: () => ({ addColorStop() {} }),
  };
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(ctx as never);
  vi.spyOn(HTMLCanvasElement.prototype, "toDataURL").mockImplementation(() => `data:image/png;base64,${btoa(fills.at(-1) ?? "")}`);
  return fills;
}

const face = async () => {
  const list = await screen.findByRole("navigation", { name: "Agentes" });
  return (await within(list).findByRole("link", { name: /Revisora/ })).querySelector("img");
};

describe("built-in avatar", () => {
  afterEach(() => vi.restoreAllMocks());

  it("without a canvas it becomes the monogram, never a white figure", async () => {
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
    renderApp({ route: "/agents/agt_default" });
    await ready();
    const img = await face();
    expect(img?.className).toContain("opacity-0");
    act(() => void fireEvent.load(img as HTMLImageElement));
    expect(await face()).toBeNull();
    const list = await screen.findByRole("navigation", { name: "Agentes" });
    expect(within(list).getByRole("link", { name: /Revisora/ }).textContent).toMatch(/^RRevisora/);
  });

  it("is painted once per colour and stays hidden until then", async () => {
    const fills = fakeCanvas();
    const first = renderApp({ route: "/agents/agt_default" });
    await ready();
    const img = await face();
    expect(img?.getAttribute("src")).toMatch(/avatars\/reviewer\.webp$/);
    const file = img?.getAttribute("src") as string;
    act(() => void fireEvent.load(img as HTMLImageElement));
    const picture = (color: string) => `data:image/png;base64,${btoa(color)}`;
    expect((await face())?.getAttribute("src")).toBe(picture("#a463f2"));
    expect((await face())?.className).not.toContain("opacity-0");
    const count = fills.length;
    expect(count).toBeGreaterThan(0);
    // Mounted again: the same picture at once, nothing painted.
    first.unmount();
    renderApp({ route: "/agents/agt_default" });
    await ready();
    expect((await face())?.getAttribute("src")).toBe(picture("#a463f2"));
    expect(fills.length).toBe(count);
    // Another colour is another picture.
    expect(paint(file, "#e11d48", 32)).toBe(picture("#e11d48"));
  });
});
