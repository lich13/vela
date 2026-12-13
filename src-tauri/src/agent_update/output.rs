//! What an update printed, made fit to show: the lines a terminal would
//! have shown, the last of them only, with addresses, logins and anything
//! that looks like a credential masked.
use super::process::Capture;
use regex::Regex;
use std::sync::LazyLock;

/// The most lines shown.
const LINES: usize = 20;
/// The most bytes shown.
const BYTES: usize = 2048;

/// The end of `out`, then of `err`, cleaned and masked; `None` where
/// nothing was printed.
pub(super) fn report(out: &Capture, err: &Capture) -> Option<String> {
    let mut lines = Vec::new();
    for capture in [out, err] {
        let (bytes, dropped) = capture.last();
        lines.extend(clean(bytes, dropped));
    }
    shown(lines)
}

/// The masked lines of `bytes`. Where what came before was let go, the
/// first line is dropped: it may be the end of one, a token cut in two.
pub(super) fn clean(bytes: &[u8], dropped: bool) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let text = ESCAPES.replace_all(&text, "");
    let mut lines: Vec<&str> = text.split('\n').collect();
    if dropped && !lines.is_empty() {
        lines.remove(0);
    }
    lines
        .into_iter()
        .map(|line| {
            // A progress bar redraws its line: what is left is its last state.
            let line = line.trim_end_matches('\r');
            let line = line.rsplit('\r').next().unwrap_or_default();
            let line: String = line
                .chars()
                .filter(|c| *c == '\t' || !c.is_control())
                .collect();
            masked(line.trim_end())
        })
        .filter(|line| !line.trim().is_empty())
        .collect()
}

/// The last lines, and of those no more than fits.
pub(super) fn shown(lines: Vec<String>) -> Option<String> {
    let from = lines.len().saturating_sub(LINES);
    let text = lines[from..].join("\n");
    if text.is_empty() {
        return None;
    }
    if text.len() <= BYTES {
        return Some(text);
    }
    let mut start = text.len() - BYTES;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    Some(format!("…{}", &text[start..]))
}

static ESCAPES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)?|\x1b[@-Z\\-_]").unwrap()
});
static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b([a-z][a-z0-9+.-]*://)([^\s/?#@]*@)?([^\s?#]*)(\?[^\s#]*)?(#\S*)?").unwrap()
});
static SCHEME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(bearer|basic)\s+[A-Za-z0-9._~+/=-]+").unwrap());
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)([A-Za-z0-9_.-]*(?:token|key|secret|password|passwd|credential|auth)[A-Za-z0-9_.-]*["']?\s*[:=]\s*)("[^"]*"|'[^']*'|[^\s,;&"']+)"#,
    )
    .unwrap()
});
static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}").unwrap()
});
static LONG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z0-9_+=-]{32,}").unwrap());

/// `line` with the login and query of each address, credentials given by
/// name or scheme, addresses of mail and long runs that look like tokens
/// all masked.
pub(super) fn masked(line: &str) -> String {
    let line = ADDRESS.replace_all(line, |found: &regex::Captures| {
        format!(
            "{}{}{}{}{}",
            &found[1],
            if found.get(2).is_some() { "***@" } else { "" },
            &found[3],
            if found.get(4).is_some() { "?***" } else { "" },
            if found.get(5).is_some() { "#***" } else { "" },
        )
    });
    let line = SCHEME.replace_all(&line, "$1 ***");
    let line = NAMED.replace_all(&line, "${1}***");
    let line = EMAIL.replace_all(&line, "***@***");
    LONG.replace_all(&line, |found: &regex::Captures| {
        let run = &found[0];
        if run.chars().any(|c| c.is_ascii_digit()) && run.chars().any(|c| c.is_ascii_alphabetic()) {
            "***".to_owned()
        } else {
            run.to_owned()
        }
    })
    .into_owned()
}
