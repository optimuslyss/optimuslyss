import { useEffect } from "react";

/** What the eyes say: the bot's state, never the only sign of it (the text next to it says it too). */
export type Mood = "idle" | "working" | "waiting" | "asleep";

/**
 * Where the eyes sit on each solid, in % of the tile: centre between them, eye height, distance
 * between centres, tilt in degrees, how much the lid covers (0 to 0.45), and the size of the second eye.
 * `one`: a single eye.
 */
type Face = { x: number; y: number; size: number; gap: number; tilt?: number; lid?: number; odd?: number; one?: true };
export const FACES: Record<string, Face> = {
  generalist: { x: 46, y: 45, size: 32, gap: 29 },
  architect: { x: 45, y: 46, size: 28, gap: 25, lid: 0.26 },
  developer: { x: 42, y: 60, size: 27, gap: 26 },
  reviewer: { x: 50, y: 54, size: 32, gap: 30, lid: 0.34 },
  analyst: { x: 44, y: 60, size: 27, gap: 27, odd: 0.78 },
  tester: { x: 57, y: 33, size: 25, gap: 23, tilt: 24 },
  coordinator: { x: 48, y: 22, size: 23, gap: 26, tilt: 4 },
  security: { x: 46, y: 46, size: 30, gap: 28, lid: 0.2 },
  writer: { x: 47, y: 63, size: 27, gap: 26, tilt: 6 },
  designer: { x: 31, y: 38, size: 24, gap: 22, tilt: -8, odd: 1.2 },
  researcher: { x: 57, y: 36, size: 27, gap: 26, tilt: 8 },
  translator: { x: 36, y: 57, size: 27, gap: 25, odd: 0.8 },
  support: { x: 45, y: 49, size: 28, gap: 28, tilt: -12, lid: 0.3 },
  ops: { x: 50, y: 46, size: 34, gap: 0, one: true },
  teacher: { x: 55, y: 49, size: 22, gap: 24, tilt: 3 },
  assistant: { x: 49, y: 30, size: 22, gap: 24 },
};
const FALLBACK: Face = { x: 50, y: 48, size: 28, gap: 27 };

/** An eye of height `h` whose lid cuts it straight, `lid` of the way down. */
function eyeShape(h: number, lid: number) {
  const [rx, ry, y] = [h * 0.44, h * 0.5, h * (lid - 0.5)];
  if (!lid) return `M0 ${-ry}A${rx} ${ry} 0 1 0 0 ${ry}A${rx} ${ry} 0 1 0 0 ${-ry}Z`;
  const x = rx * Math.sqrt(1 - (y / ry) ** 2);
  return `M${-x} ${y}A${rx} ${ry} 0 1 0 ${x} ${y}Z`;
}

/**
 * The eyes of a built-in avatar (design M3 4.3): drawn over the painted solid, so they stay white
 * with any colour. Blinks and glances come from one shared timer and short transitions: nothing
 * runs between them, and nothing moves with reduced motion, in a hidden window or after a minute
 * without input.
 */
export function BotEyes({ id, mood = "idle", small }: { id: string; mood?: Mood; small?: boolean }) {
  useEffect(keepAlive, []);
  const f = FACES[id] ?? FALLBACK;
  // In a 20 px tile the eyes need more of it to still read as eyes.
  const size = f.size * (small ? 1.18 : 1);
  const gap = f.gap * (small ? 1.12 : 1);
  const eye = (side: -1 | 1, scale: number) => {
    const h = size * scale;
    const lid = f.lid ?? 0;
    const shape = eyeShape(h, lid);
    return (
      <g key={side} transform={f.one ? undefined : `translate(${(side * gap) / 2} 0)`}>
        <path d={shape} transform="translate(0.8 1.6)" fill="#000" opacity={0.22} />
        <g className="bot-lid">
          <path d={shape} fill="#fff" />
          <g className="bot-pupil">
            {/* Lower under a lid, so it never crosses it. */}
            <circle cy={h * lid * 0.45} r={h * 0.28} fill="#15171c" />
            {!small && <circle cx={-h * 0.1} cy={h * (lid * 0.45 - 0.1)} r={h * 0.09} fill="#fff" />}
          </g>
        </g>
      </g>
    );
  };
  return (
    <svg aria-hidden viewBox="0 0 100 100" data-mood={mood} className="bot-eyes absolute inset-0 size-full">
      <g transform={`translate(${f.x} ${f.y}) rotate(${f.tilt ?? 0})`}>{f.one ? eye(1, 1) : [eye(-1, 1), eye(1, f.odd ?? 1)]}</g>
    </svg>
  );
}

/** How many `data-look` directions index.css has. */
export const GLANCES = 6;

/** With nobody at the app the eyes rest: WebKitGTK keeps about 0.4 MiB a minute while they move, 1 MiB at three times this pace (SRS §12.2). */
const REST_AFTER_MS = 60_000;
const INPUT = ["pointermove", "pointerdown", "keydown", "wheel"] as const;

let mounted = 0;
let lastInput = 0;
let timer: ReturnType<typeof setTimeout> | undefined;

/** One timer for every avatar on screen: now and then, one of them blinks or looks around. */
function keepAlive() {
  if (!mounted++) {
    for (const type of INPUT) addEventListener(type, wake, { passive: true });
    wake();
  }
  return () => {
    if (--mounted) return;
    for (const type of INPUT) removeEventListener(type, wake);
    clearTimeout(timer);
    timer = undefined;
  };
}

function wake() {
  lastInput = Date.now();
  timer ??= setTimeout(tick, 1200);
}

function tick() {
  timer = undefined;
  if (Date.now() - lastInput > REST_AFTER_MS) return; // the next input wakes them
  timer = setTimeout(tick, 3000 + Math.random() * 3000); // about as often as a person blinks
  if (document.hidden || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  const all = document.querySelectorAll<SVGElement>(".bot-eyes:not([data-mood='asleep'])");
  const el = all[Math.floor(Math.random() * all.length)];
  if (!el) return;
  if (Math.random() < 0.55) {
    el.classList.add("is-blinking");
    setTimeout(() => el.classList.remove("is-blinking"), 130);
  } else if (Math.random() < 0.6) {
    // The directions live in index.css: writing them as inline style here made WebKitGTK grow 1.5 MiB a minute.
    el.dataset.look = String(Math.floor(Math.random() * GLANCES));
  } else {
    delete el.dataset.look;
  }
}
