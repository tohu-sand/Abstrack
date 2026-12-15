//! The rows of the comment list as the window uses them: their numbers,
//! matching them against a search, and writing them out as plain text.

use crate::comments::CommentRow;
use std::collections::HashMap;
use unicode_normalization::UnicodeNormalization;

/// Each row's number: its place in reading order, from 1.
pub fn numbers_of(rows: &[CommentRow]) -> HashMap<String, usize> {
    rows.iter().enumerate().map(|(i, r)| (r.key.clone(), i + 1)).collect()
}

/// For comparing text: case, and full-width and half-width forms, do not matter.
pub fn folded(text: &str) -> String {
    text.nfkc().collect::<String>().to_lowercase()
}

/// Whether the row's text, what it marks, its author or a reply contains `query` (already folded).
pub fn row_matches(row: &CommentRow, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let own = [row.body.as_deref(), Some(row.target.as_str()), row.edit_text.as_deref(), Some(row.author.as_str())];
    let replies = row.replies.iter().flat_map(|r| [Some(r.text.as_str()), Some(r.author.as_str())]);
    own.into_iter().chain(replies).flatten().any(|f| !f.is_empty() && folded(f).contains(query))
}

/// One line of the row for a message or a list in plain text: what it marks and its text.
pub fn row_summary(row: &CommentRow) -> String {
    let edit = row.edit_text.as_deref().unwrap_or("");
    let what = match row.kind {
        "置換" => format!("「{}」→「{edit}」", row.target),
        "挿入" => format!("＋「{edit}」"),
        _ if !row.target.is_empty() => format!("「{}」", row.target),
        _ => String::new(),
    };
    let body = row.body.as_deref().unwrap_or("").replace("\r\n", " ").replace(['\r', '\n'], " ");
    [row.kind, what.as_str(), body.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The unchecked comments as plain text, one per line: page, number, what and the text.
pub fn unchecked_text(rows: &[CommentRow], numbers: &HashMap<String, usize>, file_name: &str) -> String {
    let open: Vec<&CommentRow> = rows.iter().filter(|r| !r.marked).collect();
    let mut lines = vec![format!("{file_name} の未対応 {} 件", open.len())];
    lines.extend(open.iter().map(|r| format!("p{} #{} {}", r.page + 1, numbers.get(&r.key).copied().unwrap_or(0), row_summary(r))));
    lines.join("\n")
}

/// Text for the status bar: its start and end, with the middle left out.
pub fn abbreviate(text: &str, keep: usize) -> String {
    // A selection may span the whole document. Read only the two ends.
    fn flat(chars: impl Iterator<Item = char> + Clone) -> impl Iterator<Item = char> + Clone {
        let mut space = false;
        chars.filter_map(move |ch| {
            let previous = space;
            space = ch.is_whitespace();
            if space { (!previous).then_some(' ') } else { Some(ch) }
        })
    }
    let text = text.trim();
    let mut chars = flat(text.chars());
    let mut out: String = chars.by_ref().take(keep).collect();
    if chars.clone().nth(keep + 1).is_none() {
        out.extend(chars);
    } else {
        out.push('…');
        let tail: Vec<_> = flat(text.chars().rev()).take(keep).collect();
        out.extend(tail.into_iter().rev());
    }
    out
}

/// Acrobat ends lines with a carriage return alone.
pub fn lines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_ignores_case_and_width() {
        assert_eq!(folded("ＡＢｃ１"), "abc1");
        assert_eq!(folded("ｶﾞ"), folded("ガ"));
    }

    #[test]
    fn abbreviating_keeps_both_ends() {
        assert_eq!(abbreviate("short  text", 14), "short text");
        assert_eq!(abbreviate("  あ　 い\r\nう ", 2), "あ い う");
        assert_eq!(abbreviate("  あ　 いえ\r\nう ", 2), "あ … う");
        let long = "あ".repeat(40);
        let cut = abbreviate(&long, 14);
        assert_eq!(cut.chars().count(), 29);
        assert!(cut.contains('…'));
    }
}
