//! What the owner reads before approving (A-11, A-12): the exact change each
//! action makes, on the card and in the native dialog. All of it is built here
//! from the resolved action, never from what the agent says about it.

use oly_domain::policy::{Approval, ApprovalItem, ApprovalItemKind, RiskLevel, RiskReason};

use crate::grants::visible;

/// Added text a card carries per action; what is left out is counted.
const ADDED_MAX: usize = 64 * 1024;
/// Removed text: less, so it never pushes what is added out of sight.
const REMOVED_MAX: usize = 16 * 1024;
/// Lines of content in one native dialog: more would push its buttons off the
/// screen. The dialog says how many it left out and where to read them.
const DIALOG_LINES: usize = 30;
const DIALOG_LINE_CHARS: usize = 160;

/// Commands and paths of one card, together: about 30 lines of the dialog.
pub(crate) const CARD_TEXT_MAX: usize = 3000;
/// The agent's reason is a sentence, not a page that pushes the action away.
const REASON_MAX: usize = 300;

pub(crate) fn cut_reason(s: &str) -> String {
    match s.char_indices().nth(REASON_MAX) {
        Some((at, _)) => format!("{} […]", &s[..at]),
        None => s.to_owned(),
    }
}

/// Text of several lines as shown.
pub(crate) fn lines(s: &str) -> String {
    s.split('\n').map(line).collect::<Vec<_>>().join("\n")
}

/// One line as shown: nothing invisible, tabs as spaces.
fn line(s: &str) -> String {
    visible(&s.replace('\t', "    "))
}

/// Up to `max` bytes of `lines`, each with `prefix`; the bytes left out.
fn block(lines: &[&str], prefix: &str, max: usize, out: &mut Vec<String>) -> usize {
    let mut room = max;
    let mut hidden = 0;
    for l in lines {
        let mut end = l.len().min(room);
        while !l.is_char_boundary(end) {
            end -= 1;
        }
        if end > 0 || l.is_empty() && room > 0 {
            out.push(format!("{prefix}{}", line(&l[..end])));
        }
        hidden += l.len() - end;
        room = room.saturating_sub(end + 1);
    }
    hidden
}

/// The lines that change, `- ` out and `+ ` in, without the equal start and
/// end of the text; and how many bytes did not fit.
/// shortcut: one hunk from the first to the last change; use a real diff if
/// owners approve scattered edits often.
pub(crate) fn diff(old: &str, new: &str) -> (String, u32) {
    let (a, b): (Vec<&str>, Vec<&str>) = if old.is_empty() {
        let new = new.strip_suffix('\n').unwrap_or(new);
        (vec![], new.split('\n').collect())
    } else {
        (old.split('\n').collect(), new.split('\n').collect())
    };
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let end = a[start..]
        .iter()
        .rev()
        .zip(b[start..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let mut out = Vec::new();
    if start > 0 {
        out.push(format!("@@ {} @@", start + 1));
    }
    let hidden = block(&a[start..a.len() - end], "- ", REMOVED_MAX, &mut out)
        + block(&b[start..b.len() - end], "+ ", ADDED_MAX, &mut out);
    (out.join("\n"), u32::try_from(hidden).unwrap_or(u32::MAX))
}

/// Arguments of an MCP tool, whole up to the same limit.
pub(crate) fn arguments(args: &str) -> (String, u32) {
    let mut out = Vec::new();
    let lines: Vec<&str> = args.split('\n').collect();
    let hidden = block(&lines, "", ADDED_MAX, &mut out);
    (out.join("\n"), u32::try_from(hidden).unwrap_or(u32::MAX))
}

/// At most `max` lines of `content`, a third of them for what is removed.
fn excerpt(content: &str, max: usize) -> (Vec<String>, usize) {
    let total = content.lines().count();
    let mut removed = max / 3;
    let added = content.lines().filter(|l| !l.starts_with("- ")).count();
    // Room the added lines do not need goes to the removed ones.
    removed = removed.max(max.saturating_sub(added));
    let mut out: Vec<String> = Vec::new();
    for l in content.lines() {
        if l.starts_with("- ") {
            if removed == 0 {
                continue;
            }
            removed -= 1;
        }
        if out.len() == max {
            break;
        }
        let n = l.chars().count();
        out.push(if n > DIALOG_LINE_CHARS {
            let head: String = l.chars().take(DIALOG_LINE_CHARS).collect();
            format!("{head} [… +{}]", n - DIALOG_LINE_CHARS)
        } else {
            l.to_owned()
        });
    }
    let hidden = total - out.len();
    (out, hidden)
}

fn verb(kind: ApprovalItemKind, pt: bool) -> &'static str {
    use ApprovalItemKind as K;
    match (kind, pt) {
        (K::Create, true) => "Criar o arquivo",
        (K::Create, false) => "Create the file",
        (K::Replace, true) => "Substituir o arquivo",
        (K::Replace, false) => "Replace the file",
        (K::Edit, true) => "Alterar o arquivo",
        (K::Edit, false) => "Change the file",
        (K::Delete, true) => "APAGAR",
        (K::Delete, false) => "DELETE",
        (K::Run, true) => "Rodar o comando",
        (K::Run, false) => "Run the command",
        (K::Mcp, true) => "Usar a ferramenta",
        (K::Mcp, false) => "Use the tool",
    }
}

fn risk(level: RiskLevel, reasons: &[RiskReason], pt: bool) -> String {
    let level = match (level, pt) {
        (RiskLevel::Low, true) => "Baixo",
        (RiskLevel::Low, false) => "Low",
        (RiskLevel::Medium, true) => "Médio",
        (RiskLevel::Medium, false) => "Medium",
        (RiskLevel::High, true) => "Alto",
        (RiskLevel::High, false) => "High",
    };
    let why: Vec<&str> = reasons
        .iter()
        .filter_map(|r| {
            Some(match (r, pt) {
                (RiskReason::NoUndo, true) => "não dá para desfazer pelo app",
                (RiskReason::NoUndo, false) => "the app cannot undo it",
                (RiskReason::Outside, true) => "fora da pasta do agente",
                (RiskReason::Outside, false) => "outside the agent's folder",
                (RiskReason::Network, true) => "pode enviar seus arquivos para a internet",
                (RiskReason::Network, false) => "may send your files to the internet",
                (RiskReason::Unlisted, true) => "comando fora da lista liberada",
                (RiskReason::Unlisted, false) => "command not in the allowed list",
                (RiskReason::Taint, true) => {
                    "a conversa leu conteúdo de fora, que pode ter instruído o agente"
                }
                (RiskReason::Taint, false) => {
                    "the chat read outside content that may have instructed the agent"
                }
                (RiskReason::Protected, true) => "arquivo protegido",
                (RiskReason::Protected, false) => "protected file",
                _ => return None,
            })
        })
        .collect();
    let label = if pt { "Risco" } else { "Risk" };
    if why.is_empty() {
        format!("{label}: {level}")
    } else {
        format!("{label}: {level} ({})", why.join("; "))
    }
}

/// The native dialog of an approval (D-11). What it cannot show it says, since
/// the card is drawn by the webview and the dialog is not.
pub(crate) fn dialog(card: &Approval, always: bool, pt: bool) -> String {
    let say = |p: &'static str, e: &'static str| if pt { p } else { e };
    let mut text = say("O agente quer:\n", "The agent wants to:\n").to_owned();
    let with_content = card.items.iter().filter(|i| i.content.is_some()).count();
    let share = (DIALOG_LINES / with_content.max(1)).max(3);
    for i in &card.items {
        text.push_str(&format!("\n• {}: {}\n", verb(i.kind, pt), i.resource));
        if let Some(f) = &i.folder {
            text.push_str(&format!("    {}: {f}\n", say("Pasta", "Folder")));
        }
        if i.kind == ApprovalItemKind::Run {
            text.push_str(if i.network {
                say("    Internet: LIGADA\n", "    Internet: ON\n")
            } else {
                say("    Internet: desligada\n", "    Internet: off\n")
            });
        }
        let Some(content) = &i.content else { continue };
        let (lines, hidden) = excerpt(content, share);
        for l in &lines {
            text.push_str(&format!("    {l}\n"));
        }
        if hidden > 0 || i.hidden_bytes > 0 {
            text.push_str(&if pt {
                format!("    [NÃO MOSTRADO AQUI: {}. Leia no cartão da conversa antes de confirmar.]\n",
                    left_out(hidden, i.hidden_bytes, pt))
            } else {
                format!("    [NOT SHOWN HERE: {}. Read it on the card in the chat before you confirm.]\n",
                    left_out(hidden, i.hidden_bytes, pt))
            });
        }
    }
    text.push_str(&format!("\n{}\n", risk(card.risk, &card.risk_reasons, pt)));
    if let Some(reason) = &card.agent_reason {
        text.push_str(&format!(
            "{}: \"{reason}\"\n",
            say("Motivo dado pelo agente", "Reason given by the agent")
        ));
    }
    if always && let Some(scope) = &card.always_scope {
        text.push_str(&format!(
            "\n{}: {}",
            say("E nunca mais perguntar para", "And never ask again for"),
            visible(scope)
        ));
    }
    text
}

fn left_out(lines: usize, bytes: u32, pt: bool) -> String {
    let mut parts = Vec::new();
    if lines > 0 {
        parts.push(format!("{lines} {}", if pt { "linhas" } else { "lines" }));
    }
    if bytes > 0 {
        // The card does not have these either: too long for it.
        parts.push(if pt {
            format!("{bytes} bytes que nem o cartão mostra")
        } else {
            format!("{bytes} bytes the card does not show either")
        });
    }
    parts.join(", ")
}

/// One word of a command line, quoted when it would read as several.
pub(crate) fn word(arg: &str) -> String {
    if arg.is_empty() || arg.contains(|c: char| c.is_whitespace() || matches!(c, '\'' | '"')) {
        format!("'{}'", arg.replace('\'', "'\\''"))
    } else {
        arg.to_owned()
    }
}

/// An action with no content of its own.
pub(crate) fn plain(kind: ApprovalItemKind, resource: String) -> ApprovalItem {
    ApprovalItem {
        kind,
        resource,
        folder: None,
        network: false,
        content: None,
        hidden_bytes: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_shows_only_what_changes_and_counts_what_it_cuts() {
        assert_eq!(
            diff("a\nb\nc\n", "a\nX\u{202E}\nc\n").0,
            "@@ 2 @@\n- b\n+ X⟨U+202E⟩"
        );
        assert_eq!(diff("", "um\ndois\n").0, "+ um\n+ dois");
        // A lone carriage return would hide the start of the line in a terminal.
        assert_eq!(diff("a", "a\rb").0, "- a\n+ a⟨U+000D⟩b");
        // A huge old text never pushes the new one out.
        let (text, hidden) = diff(&"velho\n".repeat(50_000), "novo");
        assert!(text.ends_with("+ novo") && hidden > 0, "{hidden}");
        let (text, hidden) = diff("", &"é".repeat(ADDED_MAX));
        assert!(text.len() <= ADDED_MAX + 2);
        assert_eq!(hidden as usize, ADDED_MAX * 2 - (text.len() - 2));
    }

    #[test]
    fn the_dialog_says_what_it_leaves_out() {
        let long: String = (0..200).map(|i| format!("linha {i}\n")).collect();
        let (content, hidden_bytes) = diff("antes", &long);
        let card = Approval {
            id: "apr_1".into(),
            task_id: "t".into(),
            agent_id: "a".into(),
            thread_id: None,
            action: oly_domain::policy::ApprovalAction::WriteOutside,
            resources: vec!["~/x".into()],
            items: vec![ApprovalItem {
                content: Some(content),
                hidden_bytes,
                ..plain(ApprovalItemKind::Replace, "~/x".into())
            }],
            folder: None,
            agent_reason: Some("confie".into()),
            risk: RiskLevel::High,
            risk_reasons: vec![RiskReason::Taint],
            always_scope: None,
            status: oly_domain::policy::ApprovalStatus::Pending,
            requested_at: String::new(),
            expires_at: String::new(),
            decided_at: None,
        };
        let text = dialog(&card, false, true);
        assert!(
            text.contains("- antes") && text.contains("+ linha 0"),
            "{text}"
        );
        assert!(text.contains("NÃO MOSTRADO AQUI: 17"), "{text}");
        assert!(text.contains("Risco: Alto (a conversa leu"), "{text}");
        assert!(text.lines().count() < 45, "{text}");
    }

    #[test]
    fn several_lines_keep_their_breaks_and_show_what_is_hidden() {
        assert_eq!(lines("a\n\tb\u{200B}"), "a\n    b⟨U+200B⟩");
    }

    #[test]
    fn words_that_read_as_several_are_quoted() {
        assert_eq!(word("a b"), "'a b'");
        assert_eq!(word("it's"), "'it'\\''s'");
        assert_eq!(word(""), "''");
        assert_eq!(word("--all"), "--all");
    }
}
