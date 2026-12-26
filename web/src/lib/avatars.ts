import type { AgentIcon } from "../api/bindings";

/**
 * The 16 built-in avatars (design M3 4.3, `web/public/avatars/`): white solids on a transparent
 * background, painted with the agent's colour. The ids are the roles of the first set and are
 * stored with each agent, so they stay; the names are the shapes. `color` is the starting colour
 * of a new agent (plan §3.5); the user may pick any `#rrggbb`.
 */
export const PRESETS = [
  { id: "generalist", pt: "Esfera", en: "Sphere", color: "#14b8a6" },
  { id: "architect", pt: "Octaedro", en: "Octahedron", color: "#4c7dff" },
  { id: "developer", pt: "Cubo", en: "Cube", color: "#43b649" },
  { id: "reviewer", pt: "Cilindro", en: "Cylinder", color: "#a463f2" },
  { id: "researcher", pt: "Esfera cortada", en: "Split sphere", color: "#38a3d8" },
  { id: "writer", pt: "Gota", en: "Drop", color: "#ef5da8" },
  { id: "designer", pt: "Onda", en: "Wave", color: "#ff6b57" },
  { id: "analyst", pt: "Prisma hexagonal", en: "Hexagonal prism", color: "#f59e2c" },
  { id: "tester", pt: "Cápsula", en: "Capsule", color: "#43b649" },
  { id: "coordinator", pt: "Toro", en: "Torus", color: "#14b8a6" },
  { id: "translator", pt: "Esferas fundidas", en: "Melted spheres", color: "#ef5da8" },
  { id: "support", pt: "Seixo", en: "Pebble", color: "#ff6b57" },
  { id: "security", pt: "Icosaedro", en: "Icosahedron", color: "#a463f2" },
  { id: "ops", pt: "Prisma torcido", en: "Twisted prism", color: "#4c7dff" },
  { id: "teacher", pt: "Discos", en: "Discs", color: "#38a3d8" },
  { id: "assistant", pt: "Arco e esfera", en: "Arch and sphere", color: "#14b8a6" },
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
