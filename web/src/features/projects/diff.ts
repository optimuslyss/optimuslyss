export type DiffLine = { kind: "hunk" | "same" | "add" | "del"; text: string; line?: number };

/** The lines of a unified diff that starts at its first `@@`: number on the side they exist. */
export function parseDiff(text: string): DiffLine[] {
  const out: DiffLine[] = [];
  let [before, after] = [0, 0];
  for (const raw of text.split("\n")) {
    const at = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@ ?(.*)$/.exec(raw);
    if (at) {
      [before, after] = [Number(at[1]), Number(at[2])];
      out.push({ kind: "hunk", text: at[3] ?? "" });
    } else if (raw.startsWith("+")) out.push({ kind: "add", text: raw.slice(1), line: after++ });
    else if (raw.startsWith("-")) out.push({ kind: "del", text: raw.slice(1), line: before++ });
    else if (raw.startsWith(" ")) {
      out.push({ kind: "same", text: raw.slice(1), line: after++ });
      before++;
    }
    // "\ No newline at end of file" and the empty end of the text say nothing here.
  }
  return out;
}

/**
 * Text of a repository on screen: control, direction and invisible characters show as `⟨U+202E⟩`,
 * so a line reads as what it is (Trojan Source). Tabs stay. Same rule as the core's `visible`.
 */
export function visible(text: string) {
  return text.replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\u{115f}\u{1160}\u{3164}\u{ffa0}]|\u{34f}|\u{17b4}|\u{17b5}/gu, (c) => (c === "\t" ? c : `⟨U+${(c.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, "0")}⟩`));
}
