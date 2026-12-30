//! What the desktop app itself says, in the language it is shown in: its
//! menus, the tray, the quick panel, notifications and dialogs. The source is
//! written in Simplified Chinese, which is the key of the dictionaries in
//! `locales/`; `src/i18n.ts` is the same for the pages.
//!
//! What is stored, logged or answered to a caller stays Simplified Chinese,
//! and is put into the language where it is shown.
use std::{
    borrow::Cow,
    collections::HashMap,
    fmt::Display,
    sync::{
        atomic::{AtomicU8, Ordering},
        LazyLock,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Locale {
    Hans,
    Hant,
    English,
}
impl Locale {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Hans => "zh-Hans",
            Self::Hant => "zh-Hant",
            Self::English => "en",
        }
    }
    /// The one a preference names, `system` being whatever the machine is in.
    fn chosen(preference: &str) -> Self {
        match preference {
            "zh-Hans" => Self::Hans,
            "zh-Hant" => Self::Hant,
            "en" => Self::English,
            _ => sys_locale::get_locale().map_or(Self::English, |tag| Self::of(&tag)),
        }
    }
    fn of(tag: &str) -> Self {
        let tag = tag.to_ascii_lowercase().replace('_', "-");
        let mut parts = tag.split('-');
        if parts.next() != Some("zh") {
            return Self::English;
        }
        let rest: Vec<_> = parts.collect();
        if rest.contains(&"hans") {
            Self::Hans
        } else if rest.iter().any(|p| ["hant", "tw", "hk", "mo"].contains(p)) {
            Self::Hant
        } else {
            Self::Hans
        }
    }
}

static SHOWN: AtomicU8 = AtomicU8::new(Locale::Hans as u8);
pub(crate) fn locale() -> Locale {
    #[cfg(test)]
    if spoken().is_some() {
        return Locale::English;
    }
    match SHOWN.load(Ordering::Acquire) {
        1 => Locale::Hant,
        2 => Locale::English,
        _ => Locale::Hans,
    }
}
/// Shows the app in what the preference names; whether that is another
/// language than before.
pub(crate) fn choose(preference: &str) -> bool {
    let next = Locale::chosen(preference);
    SHOWN.swap(next as u8, Ordering::AcqRel) != next as u8
}
#[tauri::command]
pub(crate) fn get_language() -> &'static str {
    locale().code()
}

/// A sentence with values in it, by what stands around them.
struct Template {
    parts: Vec<String>,
    to: String,
    /// How many Chinese characters it has of its own.
    han: usize,
}
struct Words {
    all: HashMap<String, String>,
    /// The one that says the most itself first.
    templates: Vec<Template>,
}
impl Words {
    fn new(gz: &[u8]) -> Self {
        Self::of(serde_json::from_reader(flate2::read::GzDecoder::new(gz)).expect("dictionary"))
    }
    fn of(all: HashMap<String, String>) -> Self {
        let mut templates: Vec<_> = all
            .iter()
            .filter_map(|(key, to)| {
                let parts = parts(key);
                let han = |c: &char| ('\u{4e00}'..='\u{9fff}').contains(c);
                (parts.len() > 1).then(|| Template {
                    han: parts.iter().flat_map(|p| p.chars()).filter(han).count(),
                    parts,
                    to: to.clone(),
                })
            })
            .collect();
        templates.sort_by(|a, b| {
            let own = |t: &Template| t.parts.iter().map(|p| p.chars().count()).sum::<usize>();
            own(b).cmp(&own(a)).then_with(|| a.parts.cmp(&b.parts))
        });
        Self { all, templates }
    }
}
fn words() -> Option<&'static Words> {
    static HANT: LazyLock<Words> =
        LazyLock::new(|| Words::new(include_bytes!(concat!(env!("OUT_DIR"), "/zh-Hant.json.gz"))));
    static ENGLISH: LazyLock<Words> =
        LazyLock::new(|| Words::new(include_bytes!(concat!(env!("OUT_DIR"), "/en.json.gz"))));
    #[cfg(test)]
    if let Some(words) = spoken() {
        return Some(words);
    }
    match locale() {
        Locale::Hans => None,
        Locale::Hant => Some(&HANT),
        Locale::English => Some(&ENGLISH),
    }
}

/// `{0}` and `{0|request|requests}`, the word for the count it holds.
struct Slot<'a> {
    at: usize,
    words: Option<(&'a str, &'a str)>,
}
/// The first slot of `text`: what is before it, the slot, and what follows.
fn slot(text: &str) -> Option<(&str, Slot<'_>, &str)> {
    let mut from = 0;
    while let Some(open) = text[from..].find('{').map(|i| i + from) {
        if let Some(close) = text[open..].find('}').map(|i| i + open) {
            let mut inner = text[open + 1..close].split('|');
            if let Some(at) = inner.next().and_then(|n| n.parse().ok()) {
                let words = inner.next().zip(inner.next());
                return Some((&text[..open], Slot { at, words }, &text[close + 1..]));
            }
        }
        from = open + 1;
    }
    None
}
fn parts(mut text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    while let Some((before, _, after)) = slot(text) {
        parts.push(before.to_owned());
        text = after;
    }
    parts.push(text.to_owned());
    parts
}
fn fill(mut text: &str, values: &[String]) -> String {
    let mut filled = String::new();
    while let Some((before, slot, after)) = slot(text) {
        filled.push_str(before);
        let value = values.get(slot.at).map_or("", String::as_str);
        filled.push_str(match slot.words {
            Some((one, _)) if value == "1" => one,
            Some((_, many)) => many,
            None => value,
        });
        text = after;
    }
    filled.push_str(text);
    filled
}

/// The text of `key`, with `{0}` where its first value goes. None where that is
/// the key itself: in Simplified Chinese, and where nobody has put it yet.
pub(crate) fn translated(key: &str, values: &[String]) -> Option<String> {
    let to = words()?.all.get(key)?;
    Some(fill(to, values))
}
/// What `tr!` expands to; `template` has a `{}` for each value.
pub(crate) fn say(template: &str, values: &[&dyn Display]) -> String {
    let mut key = String::new();
    for (at, part) in template.split("{}").enumerate() {
        if at > 0 {
            key.push_str(&format!("{{{}}}", at - 1));
        }
        key.push_str(part);
    }
    let values: Vec<_> = values.iter().map(ToString::to_string).collect();
    translated(&key, &values).unwrap_or_else(|| fill(&key, &values))
}
/// The text in the language shown. Its values are `{}`: one that is to be
/// formatted in its own way is formatted before it is handed over.
macro_rules! tr {
    ($text:literal $(, $value:expr)* $(,)?) => {{
        // Counted by the compiler, as `format!` would.
        let _ = || format!($text $(, $value)*);
        $crate::i18n::say($text, &[$(&$value as &dyn std::fmt::Display),*])
    }};
}
pub(crate) use tr;

/// What stands in the places of a template, where the text was made from it.
fn values<'a>(parts: &[String], text: &'a str) -> Option<Vec<&'a str>> {
    let (last, rest) = parts.split_last()?;
    let mut left = text.strip_prefix(rest.first()?.as_str())?;
    let mut values = Vec::with_capacity(rest.len());
    for part in &rest[1..] {
        let at = left.find(part.as_str())?;
        values.push(&left[..at]);
        left = &left[at + part.len()..];
    }
    values.push(left.strip_suffix(last.as_str())?);
    Some(values)
}
/// How many Chinese characters a template has of its own for a value within
/// another to be taken for a sentence made from it.
const SENTENCE: usize = 4;
/// What Vela said, here or on a server, in the language shown. Only text it
/// wrote itself is to be handed to this. What is unknown stays as it came. So
/// do the values within a sentence, a name or an upstream's own words among
/// them, but for a term of Vela's and for a sentence that is plainly its own.
/// One after a colon at the end, or within a template that is nothing but
/// punctuation, is looked up like any other.
pub(crate) fn said(text: &str) -> Cow<'_, str> {
    words()
        .and_then(|words| sentence(words, text, 0))
        .map_or(Cow::Borrowed(text), Cow::Owned)
}
fn sentence(words: &Words, text: &str, own: usize) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    if let Some(whole) = words.all.get(text) {
        return Some(whole.clone());
    }
    for template in words.templates.iter().filter(|t| t.han >= own) {
        let Some(found) = values(&template.parts, text) else {
            continue;
        };
        let last = found.len() - 1;
        let wordless = !template
            .parts
            .iter()
            .any(|p| p.contains(char::is_alphanumeric));
        let told: Vec<_> = found
            .iter()
            .enumerate()
            .map(|(at, value)| {
                let opened = at == last
                    && template.parts[last + 1].is_empty()
                    && template.parts[last].ends_with('：');
                let own = if wordless || opened { 0 } else { SENTENCE };
                sentence(words, value, own).unwrap_or_else(|| (*value).to_owned())
            })
            .collect();
        return Some(fill(&template.to, &told));
    }
    None
}

#[cfg(test)]
thread_local! {
    static SPOKEN: std::cell::Cell<Option<&'static Words>> = const { std::cell::Cell::new(None) };
}
#[cfg(test)]
fn spoken() -> Option<&'static Words> {
    SPOKEN.get()
}
/// Runs `told` in English by `words`, on this thread alone: the language shown
/// is one for all of a process, which is all of the tests.
#[cfg(test)]
pub(crate) fn in_english<T>(words: &[(&str, &str)], told: impl FnOnce() -> T) -> T {
    let own = |(key, to): &(&str, &str)| (key.to_string(), to.to_string());
    let words = Words::of(words.iter().map(own).collect());
    SPOKEN.set(Some(Box::leak(Box::new(words))));
    let told = told();
    SPOKEN.set(None);
    told
}

#[cfg(test)]
#[path = "i18n_tests.rs"]
mod tests;
