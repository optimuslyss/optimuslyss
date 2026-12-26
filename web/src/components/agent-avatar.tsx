import { useEffect, useState, type CSSProperties } from "react";
import type { Agent, AgentIcon } from "../api/bindings";
import { useCore, type Api } from "../core/core";
import { PRESETS } from "../lib/avatars";
import { cn } from "../lib/utils";
import { BotEyes, type Mood } from "./bot-eyes";

export type AvatarSize = 20 | 24 | 32 | 40 | 64;

/** Uploaded images by `agent:version`: fetched once per session, then shared (`agent.icon_image`). */
const images = new Map<string, Promise<string>>();

function iconImage(api: Api, agentId: string, version: string) {
  const key = `${agentId}:${version}`;
  let p = images.get(key);
  if (!p) {
    p = api.agentIconImage({ agent_id: agentId }).then((r) => r.data_url);
    p.catch(() => images.delete(key)); // a later render may try again
    images.set(key, p);
  }
  return p;
}

function useIconImage(agentId: string | undefined, icon: AgentIcon) {
  const { api } = useCore();
  const version = icon.kind === "image" ? icon.version : undefined;
  const [loaded, setLoaded] = useState<{ key: string; url?: string }>();
  const key = agentId && version ? `${agentId}:${version}` : undefined;
  useEffect(() => {
    if (!agentId || !version || !key) return;
    let live = true;
    iconImage(api, agentId, version).then(
      (url) => live && setLoaded({ key, url }),
      () => live && setLoaded({ key }),
    );
    return () => {
      live = false;
    };
  }, [api, agentId, version, key]);
  return loaded?.key === key ? loaded : undefined;
}

/**
 * Design 5.4.1 `AgentAvatar`. A built-in avatar is a white figure on a transparent background,
 * multiplied by the agent's colour: a mask layer paints the figure's shape in the colour and the
 * image is blended over it with `multiply`, so the shading stays (plan §3.5). The tile behind it is
 * the same colour, much lighter. `isolation: isolate` keeps the blend inside the tile. Decorative
 * when the agent's name is next to it (`alt=""`); `labelled` names it when it stands alone.
 */
export function AgentAvatar({
  agent,
  icon = agent?.icon ?? { kind: "preset", id: "generalist", color: "#14b8a6" },
  name = agent?.name ?? "",
  size,
  labelled,
  mood,
  className,
}: {
  agent?: Pick<Agent, "id" | "name" | "icon" | "archived_at">;
  icon?: AgentIcon;
  name?: string;
  size: AvatarSize;
  labelled?: boolean;
  /** Shown by the eyes of a built-in avatar. */
  mood?: Mood;
  className?: string;
}) {
  const [failed, setFailed] = useState<string>();
  const image = useIconImage(agent?.id, icon);
  const preset = icon.kind === "preset" ? PRESETS.find((p) => p.id === icon.id) : undefined;
  const src = preset ? `${import.meta.env.BASE_URL}avatars/${preset.id}.webp` : icon.kind === "image" ? image?.url : undefined;
  const showImage = !!src && failed !== src;
  const box: CSSProperties = { width: size, height: size, borderRadius: size < 24 ? 4 : size < 40 ? 7 : 10 };
  const a11y = labelled ? { role: "img", "aria-label": name } : { "aria-hidden": true };
  const tile = cn("relative inline-flex shrink-0 items-center justify-center overflow-hidden", icon.kind !== "preset" && "border border-border bg-sunken", agent?.archived_at && "opacity-60", className);

  if (icon.kind === "emoji")
    return (
      <span {...a11y} className={tile} style={box}>
        <span aria-hidden style={{ fontSize: Math.round(size * 0.6), lineHeight: 1 }}>
          {icon.value}
        </span>
      </span>
    );

  if (!showImage || (icon.kind === "image" && !image))
    return (
      <span {...a11y} className={cn(tile, "font-semibold text-foreground")} style={{ ...box, fontSize: size >= 40 ? 15 : size >= 24 ? 13 : 11 }}>
        <span aria-hidden>{[...name.trim()][0]?.toUpperCase() ?? "?"}</span>
      </span>
    );

  return (
    <span {...a11y} className={tile} style={{ ...box, isolation: "isolate", background: icon.kind === "preset" ? `color-mix(in oklab, ${icon.color} 14%, var(--surface))` : undefined }}>
      {icon.kind === "preset" && <span aria-hidden className="avatar-paint absolute inset-0" style={{ "--avatar-url": `url("${src}")`, "--avatar-color": icon.color } as CSSProperties} />}
      <img
        src={src}
        alt=""
        width={size}
        height={size}
        loading="lazy"
        decoding="async"
        draggable={false}
        onError={() => setFailed(src)}
        className={cn("relative block size-full", icon.kind === "preset" && "mix-blend-multiply")}
      />
      {icon.kind === "preset" && (
        <>
          <span aria-hidden className="avatar-shine absolute inset-0" style={{ "--avatar-url": `url("${src}")` } as CSSProperties} />
          <BotEyes id={icon.id} mood={agent?.archived_at ? "asleep" : mood} small={size <= 24} />
        </>
      )}
    </span>
  );
}
