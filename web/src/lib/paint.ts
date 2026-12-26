/**
 * The built-in avatars, painted once in the agent's colour and reused as a plain image. Masks and
 * blend modes in every tile do the same, but WebKitGTK pays for them in memory on each one (SRS §12.2).
 */
const SIDE = 128;
/** Dragging the colour field paints a new set at every step: only the latest stay. */
const MAX = 200;

/** The white solids already loaded, by file. */
const solids = new Map<string, HTMLCanvasElement>();
const painted = new Map<string, string>();

function canvas(side: number) {
  const el = document.createElement("canvas");
  el.width = el.height = side;
  // Read back once and thrown away: no GPU buffers for it.
  const ctx = el.getContext("2d", { willReadFrequently: true });
  if (!ctx) return undefined;
  ctx.imageSmoothingQuality = "high";
  return { el, ctx };
}

/** Keeps a loaded solid to paint from; false when there is no canvas. */
export function addSolid(src: string, img: HTMLImageElement): boolean {
  if (solids.has(src)) return true;
  const c = canvas(SIDE);
  if (!c) return false;
  c.ctx.drawImage(img, 0, 0, SIDE, SIDE);
  solids.set(src, c.el);
  return true;
}

/** A data URL sharp enough for a `size` px tile on a 2x screen; undefined until `addSolid(src)`. */
export function paint(src: string, color: string, size: number): string | undefined {
  const side = size > 32 ? SIDE : SIDE / 2;
  const key = `${src} ${color} ${side}`;
  const solid = solids.get(src);
  const done = painted.get(key);
  if (done || !solid) return done;

  const c = canvas(side);
  if (!c) return undefined;
  const { el, ctx } = c;
  ctx.drawImage(solid, 0, 0, side, side);
  ctx.globalCompositeOperation = "multiply";
  ctx.fillStyle = color;
  ctx.fillRect(0, 0, side, side);
  // The light the multiply cannot give: a soft gloss on the lit side (design M3 4.3).
  const gloss = ctx.createRadialGradient(side * 0.3, side * 0.18, 0, side * 0.3, side * 0.18, side * 1.08);
  gloss.addColorStop(0, "rgb(255 255 255 / 0.55)");
  gloss.addColorStop(0.38, "rgb(255 255 255 / 0.12)");
  gloss.addColorStop(0.62, "rgb(255 255 255 / 0)");
  ctx.globalCompositeOperation = "soft-light";
  ctx.fillStyle = gloss;
  ctx.fillRect(0, 0, side, side);
  // Both fills covered the whole square: back to the figure's shape.
  ctx.globalCompositeOperation = "destination-in";
  ctx.drawImage(solid, 0, 0, side, side);

  const url = el.toDataURL();
  if (painted.size >= MAX) painted.delete(painted.keys().next().value as string);
  painted.set(key, url);
  return url;
}
