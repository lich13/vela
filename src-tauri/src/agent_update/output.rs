//! What an update printed, made fit to show: the lines a terminal would
//! have shown, the last of them only, with the user's home as `~`, and
//! addresses, logins and anything that looks like a credential masked, or
//! the whole line left out where it cannot be told what to mask.
use super::process::Capture;
use regex::Regex;
use std::sync::LazyLock;

/// The most lines shown.
const LINES: usize = 20;
/// The most bytes shown.
const BYTES: usize = 2048;
/// What stands for lines left out.
pub(super) const LEFT_OUT: &str = "（省略了可能含凭据的输出）";

/// The end of `out`, then of `err`, cleaned and masked, with `homes` as
/// `~`; `None` where nothing was printed.
pub(super) fn report(out: &Capture, err: &Capture, homes: &[String]) -> Option<String> {
    let mut lines = Vec::new();
    for capture in [out, err] {
        let (bytes, dropped) = capture.last();
        lines.extend(clean(bytes, dropped, homes));
    }
    shown(lines)
}

/// The masked lines of `bytes`. Where what came before was let go, the
/// first line is dropped: it may be the end of one, a token cut in two.
pub(super) fn clean(bytes: &[u8], dropped: bool, homes: &[String]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let text = ESCAPES.replace_all(&text, "");
    let mut lines: Vec<&str> = text.split('\n').collect();
    if dropped && !lines.is_empty() {
        lines.remove(0);
    }
    let mut kept: Vec<String> = Vec::new();
    for line in lines {
        // A progress bar redraws its line: what is left is its last state.
        let line = line.trim_end_matches('\r');
        let line = line.rsplit('\r').next().unwrap_or_default();
        let line: String = line
            .chars()
            .filter(|c| *c == '\t' || !c.is_control())
            .collect();
        let line = fit(line.trim_end(), homes);
        if line.trim().is_empty()
            || (line == LEFT_OUT && kept.last().is_some_and(|l| l == LEFT_OUT))
        {
            continue;
        }
        kept.push(line);
    }
    kept
}

/// `line` as shown: its homes as `~` and masked, or [`LEFT_OUT`] where it
/// still names a credential after masking, as in `--token <value>`.
pub(super) fn fit(line: &str, homes: &[String]) -> String {
    let line = masked(&unhomed(line, homes));
    if CREDENTIAL.is_match(&MASKED.replace_all(&line, "")) {
        LEFT_OUT.to_owned()
    } else {
        line
    }
}

/// The user's home directories as an update may print them: from `vars`,
/// the values of `HOME` and `USERPROFILE`, also with `/` for `\` and with
/// `\` doubled as JSON writes it, the longest first. The root of a drive or
/// of the system is no one's home.
pub(super) fn homes_of(vars: impl IntoIterator<Item = Option<String>>) -> Vec<String> {
    let mut homes: Vec<String> = Vec::new();
    for home in vars.into_iter().flatten() {
        let home = home.trim_end_matches(['/', '\\']);
        if home.len() < 3 || !home.contains(['/', '\\']) {
            continue;
        }
        for form in [
            home.to_owned(),
            home.replace('\\', "/"),
            home.replace('\\', "\\\\"),
        ] {
            if !homes.contains(&form) {
                homes.push(form);
            }
        }
    }
    homes.sort_by_key(|home| std::cmp::Reverse(home.len()));
    homes
}

/// The user's home directories, from the environment and as the system
/// knows the user's.
pub(super) fn homes() -> Vec<String> {
    homes_of([
        std::env::var("HOME").ok(),
        std::env::var("USERPROFILE").ok(),
        dirs::home_dir().map(|home| home.to_string_lossy().into_owned()),
    ])
}

/// `line` with each of `homes` as `~` where it is a whole directory, its
/// case aside: Windows and macOS do not tell case apart.
fn unhomed(line: &str, homes: &[String]) -> String {
    let mut line = line.to_owned();
    for home in homes {
        let lower = line.to_ascii_lowercase();
        let wanted = home.to_ascii_lowercase();
        let mut shown = String::with_capacity(line.len());
        let (mut copied, mut from) = (0, 0);
        while let Some(at) = lower[from..].find(&wanted) {
            let (start, end) = (from + at, from + at + wanted.len());
            let whole = line[end..]
                .chars()
                .next()
                .is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '.' | '_' | '-')));
            if whole {
                shown.push_str(&line[copied..start]);
                shown.push('~');
                copied = end;
            }
            from = end;
        }
        shown.push_str(&line[copied..]);
        line = shown;
    }
    line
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
/// A credential given by name or scheme, once masked.
static MASKED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)[A-Za-z0-9_.-]*(?:token|key|secret|password|passwd|credential|auth)[A-Za-z0-9_.-]*["']?\s*[:=]\s*\*\*\*|\b(?:bearer|basic) \*\*\*"#,
    )
    .unwrap()
});
/// What names a credential.
static CREDENTIAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)token|key|secret|passw(?:or)?d|passphrase|authorization|credential|cookie")
        .unwrap()
});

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
