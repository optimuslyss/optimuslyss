import type { AgentIcon } from "../api/bindings";

/**
 * The 16 built-in avatars (design M3 4.3, `web/public/avatars/`): white solids on a transparent
 * background, painted with the agent's colour. The ids are the roles of the first set and are
 * stored with each agent, so they stay; the names are the shapes. `color` is the starting colour
 * of a new agent (plan §3.5); the user may pick any `#rrggbb`.
 */
export const PRESETS = [
  { id: "generalist", pt: "Esfera", en: "Sphere", color: "#0f8a8a" },
  { id: "architect", pt: "Octaedro", en: "Octahedron", color: "#3b6fd4" },
  { id: "developer", pt: "Cubo", en: "Cube", color: "#3d8b37" },
  { id: "reviewer", pt: "Cilindro", en: "Cylinder", color: "#9b4dca" },
  { id: "researcher", pt: "Esfera cortada", en: "Split sphere", color: "#6b7a8c" },
  { id: "writer", pt: "Gota", en: "Drop", color: "#c2408f" },
  { id: "designer", pt: "Onda", en: "Wave", color: "#d64545" },
  { id: "analyst", pt: "Prisma hexagonal", en: "Hexagonal prism", color: "#a0643c" },
  { id: "tester", pt: "Cápsula", en: "Capsule", color: "#3d8b37" },
  { id: "coordinator", pt: "Toro", en: "Torus", color: "#0f8a8a" },
  { id: "translator", pt: "Esferas fundidas", en: "Melted spheres", color: "#c2408f" },
  { id: "support", pt: "Seixo", en: "Pebble", color: "#d64545" },
  { id: "security", pt: "Icosaedro", en: "Icosahedron", color: "#9b4dca" },
  { id: "ops", pt: "Prisma torcido", en: "Twisted prism", color: "#3b6fd4" },
  { id: "teacher", pt: "Discos", en: "Discs", color: "#6b7a8c" },
  { id: "assistant", pt: "Arco e esfera", en: "Arch and sphere", color: "#0f8a8a" },
] as const;

export type PresetId = (typeof PRESETS)[number]["id"];

/** Suggested roles under the Role field (design 5.2): the first 8 are shown, the rest filter in. */
export const ROLES: { key: string; avatar: PresetId }[] = [
  { key: "developer", avatar: "developer" },
  { key: "reviewer", avatar: "reviewer" },
  { key: "architect", avatar: "architect" },
  { key: "researcher", avatar: "researcher" },
  { key: "writer", avatar: "writer" },
  { key: "designer", avatar: "designer" },
  { key: "analyst", avatar: "analyst" },
  { key: "tester", avatar: "tester" },
  { key: "generalist", avatar: "generalist" },
  { key: "coordinator", avatar: "coordinator" },
  { key: "translator", avatar: "translator" },
  { key: "support", avatar: "support" },
  { key: "security", avatar: "security" },
  { key: "ops", avatar: "ops" },
  { key: "teacher", avatar: "teacher" },
  { key: "assistant", avatar: "assistant" },
];

export function presetIcon(id: string): AgentIcon {
  const p = PRESETS.find((x) => x.id === id) ?? PRESETS[0];
  return { kind: "preset", id: p.id, color: p.color };
}

export const isHexColor = (c: string) => /^#[0-9a-f]{6}$/i.test(c);

/** Fold case and accents for local search ("revisao" finds "Revisão"). */
export function fold(s: string) {
  return s.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
}
