//! pi's own files, changed in place. `models.json` may hold `//` comments,
//! block comments and trailing commas: they are turned to spaces of the same
//! length before the text is read, so an offset found in what is read is one
//! into the file, and every edit is made on the file's own bytes.
//! `settings.json` is plain JSON, and so is pi-web-access's
//! `web-search.json`, read the same way. Only the gateway's own members are written;
//! everything else keeps its bytes, comments, order and line ends.
use super::super::claude_config::{insertion, object, Member};
use super::super::client::PI_NODES;
use crate::errors::code;
use crate::storage::{AppError, Result};
use serde::{de::IgnoredAny, ser::SerializeMap, Serialize, Serializer};
use serde_json::Value;
use std::ops::Range;

/// The name of the node of pi's own providers in `models.json`; a link to
/// another platform's gateway has a node of its own beside it.
pub(crate) const NODE: &str = "vela";
/// The pattern of `enabledModels` that takes in every model of `node`.
pub(crate) fn scope(node: &str) -> String {
    format!("{node}/*")
}

fn unreadable() -> AppError {
    AppError::new(
        code::CONFIG,
        "pi 的 models.json 无法解析，请修正后重试；未写入任何内容",
    )
}
fn unreadable_settings() -> AppError {
    AppError::new(
        code::CONFIG,
        "pi 的 settings.json 不是有效 JSON，请修正后重试；未写入任何内容",
    )
}
fn unsafe_edit() -> AppError {
    AppError::new(code::CONFIG, "改写后的 pi 配置未通过校验，已放弃写入")
}

/// `text` with what pi drops before reading it, `//` comments and trailing
/// commas, turned to spaces; block comments, which pi cannot read, and a
/// leading byte order mark too. Line ends stay. Also says whether a block
/// comment was there.
pub(crate) fn blank(text: &str) -> (String, bool) {
    let source = text.as_bytes();
    let mut out = source.to_vec();
    let mut blocks = false;
    // The last comma, while only space and comments have followed it.
    let mut comma = None;
    let mut at = 0;
    if source.starts_with(b"\xEF\xBB\xBF") {
        out[..3].fill(b' ');
        at = 3;
    }
    while at < source.len() {
        match (source[at], source.get(at + 1)) {
            (b'"', _) => {
                comma = None;
                at += 1;
                while at < source.len() {
                    match source[at] {
                        b'\\' => at += 2,
                        b'"' => {
                            at += 1;
                            break;
                        }
                        _ => at += 1,
                    }
                }
            }
            (b'/', Some(b'/')) => {
                while at < source.len() && source[at] != b'\n' {
                    if source[at] != b'\r' {
                        out[at] = b' ';
                    }
                    at += 1;
                }
            }
            (b'/', Some(b'*')) => {
                blocks = true;
                let end = text[at + 2..]
                    .find("*/")
                    .map_or(source.len(), |end| at + 2 + end + 2);
                for byte in &mut out[at..end] {
                    if !matches!(*byte, b'\n' | b'\r') {
                        *byte = b' ';
                    }
                }
                at = end;
            }
            (b',', _) => {
                comma = Some(at);
                at += 1;
            }
            (b'}' | b']', _) => {
                if let Some(comma) = comma.take() {
                    out[comma] = b' ';
                }
                at += 1;
            }
            (byte, _) => {
                if !byte.is_ascii_whitespace() {
                    comma = None;
                }
                at += 1;
            }
        }
    }
    // Only ASCII bytes and whole comments were replaced.
    let out = String::from_utf8(out).expect("blanking keeps the text UTF-8");
    (out, blocks)
}

/// The spaces and tabs that open the line `at` is on.
fn line_indent(text: &str, at: usize) -> String {
    text[..at]
        .rsplit('\n')
        .next()
        .unwrap_or("")
        .chars()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .collect()
}
/// The indent `insertion` gives a member added to the object that opens at
/// `start`, which already holds `fields`.
fn member_indent(text: &str, start: usize, fields: &[Member]) -> String {
    match fields.first() {
        Some(first) => line_indent(text, first.span.start),
        None => format!("{}  ", line_indent(text, start)),
    }
}
/// `value` written as the file writes its own: over several lines, one
/// `unit` deeper per level, from `indent`, when the file has more than one
/// line, else on one.
fn layout<T: Serialize + ?Sized>(
    value: &T,
    indent: &str,
    unit: &str,
    newline: &str,
    multiline: bool,
) -> String {
    if !multiline {
        return serde_json::to_string(value).expect("a node serializes");
    }
    let mut out = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(unit.as_bytes());
    let mut writer = serde_json::Serializer::with_formatter(&mut out, formatter);
    value.serialize(&mut writer).expect("a node serializes");
    String::from_utf8(out)
        .expect("JSON is UTF-8")
        .replace('\n', &format!("{newline}{indent}"))
}
fn newline(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}
/// The bytes that go with the member or element at `span` when it is taken
/// out, so that taking out what `insertion` put in leaves the text as it
/// was: the comma before it, with only space between; else the comma after
/// it, with its whole line where nothing else stands on it, or the space
/// that follows; with neither, the space before it. A comment stays.
fn cut(text: &str, span: Range<usize>) -> Range<usize> {
    let bytes = text.as_bytes();
    let (mut start, mut end) = (span.start, span.end);
    let space = |b: &u8| b.is_ascii_whitespace();
    let mut after = end;
    while bytes.get(after).is_some_and(space) {
        after += 1;
    }
    let mut before = start;
    while before > 0 && space(&bytes[before - 1]) {
        before -= 1;
    }
    let comma_after = before == 0 || bytes[before - 1] != b',';
    let comma_after = comma_after && bytes.get(after) == Some(&b',');
    if before > 0 && bytes[before - 1] == b',' {
        start = before - 1;
    } else if comma_after {
        end = after + 1;
    } else {
        start = before;
    }
    let line = text[..span.start].rfind('\n').map_or(0, |at| at + 1);
    let mut rest = end;
    while matches!(bytes.get(rest), Some(b' ' | b'\t')) {
        rest += 1;
    }
    if text[line..span.start]
        .bytes()
        .all(|b| matches!(b, b' ' | b'\t'))
    {
        match (bytes.get(rest), bytes.get(rest + 1)) {
            (Some(b'\n'), _) if comma_after || start >= line => return line..rest + 1,
            (Some(b'\r'), Some(b'\n')) if comma_after || start >= line => return line..rest + 2,
            _ => {}
        }
    }
    if comma_after {
        end = rest;
    }
    start..end
}
fn unique(members: &[Member], key: &str, invalid: fn() -> AppError) -> Result<Option<usize>> {
    let mut found = members.iter().enumerate().filter(|(_, m)| m.key == key);
    let first = found.next().map(|(index, _)| index);
    if found.next().is_some() {
        return Err(invalid());
    }
    Ok(first)
}
fn edited(text: &str, range: Range<usize>, with: &str) -> String {
    let mut out = String::with_capacity(text.len() + with.len());
    out.push_str(&text[..range.start]);
    out.push_str(with);
    out.push_str(&text[range.end..]);
    out
}
/// An object of one member, `name`, whose value is `value`.
struct One<'a, T: Serialize>(&'a str, &'a T);
impl<T: Serialize> Serialize for One<'_, T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(1))?;
        map.serialize_entry(self.0, self.1)?;
        map.end()
    }
}
#[derive(Serialize)]
struct Root<'a, T: Serialize> {
    providers: One<'a, T>,
}

/// The `models.json` the gateway makes when there is none: the node `name`
/// alone.
pub(crate) fn fresh<T: Serialize>(name: &str, node: &T) -> String {
    let root = Root {
        providers: One(name, node),
    };
    format!("{}\n", layout(&root, "", "  ", "\n", true))
}

/// The document as read and the value it holds with the node `name` taken out.
fn without_node(mut value: Value, name: &str) -> (Value, Option<Value>) {
    let mut node = None;
    if let Some(providers) = value.get_mut("providers").and_then(Value::as_object_mut) {
        node = providers.remove(name);
        if providers.is_empty() {
            value.as_object_mut().map(|root| root.remove("providers"));
        }
    }
    (value, node)
}

/// `models.json` as read, and where its providers are.
pub(crate) struct Models {
    raw: String,
    blank: String,
    value: Value,
    /// The file holds a block comment, and pi reads none of it then.
    pub block_comments: bool,
    /// Where the root object opens, and its members.
    start: usize,
    root: Vec<Member>,
    /// The `providers` member among those, and the members of its object.
    providers: Option<(usize, Vec<Member>)>,
}
impl Models {
    pub(crate) fn parse(raw: &str) -> Result<Self> {
        let (blank, block_comments) = blank(raw);
        let value: Value = serde_json::from_str(&blank).map_err(|_| unreadable())?;
        if !value.is_object() {
            return Err(unreadable());
        }
        let start = blank.len() - blank.trim_start().len();
        let root = object(&blank, start, unreadable)?;
        let providers = match unique(&root, "providers", unreadable)? {
            Some(index) if value["providers"].is_object() => {
                let members = object(&blank, root[index].span.start, unreadable)?;
                for name in PI_NODES {
                    unique(&members, name, unreadable)?;
                }
                Some((index, members))
            }
            Some(_) => return Err(unreadable()),
            None => None,
        };
        Ok(Self {
            raw: raw.to_owned(),
            blank,
            value,
            block_comments,
            start,
            root,
            providers,
        })
    }
    fn member(&self, name: &str) -> Option<&Member> {
        let (_, members) = self.providers.as_ref()?;
        members.iter().find(|m| m.key == name)
    }
    /// The node `name` as it stands in the file.
    pub(crate) fn node(&self, name: &str) -> Option<&Value> {
        self.value.get("providers")?.get(name)
    }
    /// The indent one level adds: the root's first member's, else two spaces.
    fn unit(&self) -> String {
        let unit = self
            .root
            .first()
            .map(|first| line_indent(&self.raw, first.start))
            .unwrap_or_default();
        if unit.is_empty() {
            "  ".into()
        } else {
            unit
        }
    }
    /// The file with `node` in place of the one named `name` there, or added.
    pub(crate) fn with_node<T: Serialize>(&self, name: &str, node: &T) -> Result<String> {
        let text = &self.raw;
        let (newline, multiline, unit) = (newline(text), text.contains('\n'), self.unit());
        let (range, with) = match (&self.providers, self.member(name)) {
            (Some(_), Some(member)) => (
                member.span.clone(),
                layout(
                    node,
                    &line_indent(text, member.start),
                    &unit,
                    newline,
                    multiline,
                ),
            ),
            // An empty object with nothing written in it is written anew.
            (Some((index, members)), None)
                if members.is_empty()
                    && text[self.root[*index].span.clone()]
                        == self.blank[self.root[*index].span.clone()] =>
            {
                let member = &self.root[*index];
                let indent = line_indent(text, member.start);
                let value = layout(&One(name, node), &indent, &unit, newline, multiline);
                (member.span.clone(), value)
            }
            (Some((index, members)), None) => {
                let open = self.root[*index].span.start;
                let indent = member_indent(text, open, members);
                let value = layout(node, &indent, &unit, newline, multiline);
                insertion(text, open, members, vec![(name.into(), value)])
            }
            (None, _) => {
                let indent = member_indent(text, self.start, &self.root);
                let value = layout(&One(name, node), &indent, &unit, newline, multiline);
                insertion(
                    text,
                    self.start,
                    &self.root,
                    vec![("providers".into(), value)],
                )
            }
        };
        let out = edited(text, range, &with);
        let node = serde_json::to_value(node).map_err(|_| unsafe_edit())?;
        self.check(&out, name, Some(&node))?;
        Ok(out)
    }
    /// The file without the node `name`; none when it has none.
    pub(crate) fn without(&self, name: &str) -> Result<Option<String>> {
        let Some(member) = self.member(name) else {
            return Ok(None);
        };
        let out = edited(&self.raw, cut(&self.raw, member.start..member.span.end), "");
        self.check(&out, name, None)?;
        Ok(Some(out))
    }
    /// `out` reads as pi reads it, holds `node` as the node `name` and is
    /// otherwise what the file held.
    fn check(&self, out: &str, name: &str, node: Option<&Value>) -> Result<()> {
        let after: Value = serde_json::from_str(&blank(out).0).map_err(|_| unsafe_edit())?;
        let (before, _) = without_node(self.value.clone(), name);
        let (after, written) = without_node(after, name);
        if before != after || written.as_ref() != node {
            return Err(unsafe_edit());
        }
        Ok(())
    }
}
/// A file of no more than an empty `providers`, written as the gateway
/// writes one, without a comment.
pub(crate) fn is_shell(text: &str) -> bool {
    let (blanked, _) = blank(text);
    blanked == text
        && serde_json::from_str::<Value>(text)
            .is_ok_and(|value| value == serde_json::json!({"providers": {}}))
}

/// The elements of the array that opens at `start`.
fn elements(text: &str, start: usize) -> Result<Vec<Range<usize>>> {
    let bytes = text.as_bytes();
    let skip = |at: &mut usize| {
        while bytes.get(*at).is_some_and(u8::is_ascii_whitespace) {
            *at += 1;
        }
    };
    let mut at = start + 1;
    let mut out = Vec::new();
    loop {
        skip(&mut at);
        if bytes.get(at) == Some(&b']') {
            return Ok(out);
        }
        let mut stream = serde_json::Deserializer::from_str(&text[at..]).into_iter::<IgnoredAny>();
        match stream.next() {
            Some(Ok(_)) => {}
            _ => return Err(unreadable_settings()),
        }
        let end = at + stream.byte_offset();
        out.push(at..end);
        at = end;
        skip(&mut at);
        match bytes.get(at) {
            Some(b',') => at += 1,
            Some(b']') => return Ok(out),
            _ => return Err(unreadable_settings()),
        }
    }
}

/// The keys of `settings.json` the gateway may write.
pub(crate) const PROVIDER: &str = "defaultProvider";
pub(crate) const MODEL: &str = "defaultModel";
pub(crate) const ENABLED: &str = "enabledModels";

/// `settings.json` as read: plain JSON, a byte order mark aside.
pub(crate) struct Settings {
    raw: String,
    text: String,
    value: Value,
    start: usize,
    root: Vec<Member>,
}
impl Settings {
    /// The file, or with none an empty object to be written as pi writes one.
    pub(crate) fn parse(raw: Option<&str>) -> Result<Self> {
        let raw = raw.unwrap_or("{\n}\n");
        let text = match raw.strip_prefix('\u{feff}') {
            Some(rest) => format!("   {rest}"),
            None => raw.to_owned(),
        };
        let value: Value = serde_json::from_str(&text).map_err(|_| unreadable_settings())?;
        if !value.is_object() {
            return Err(unreadable_settings());
        }
        let start = text.len() - text.trim_start().len();
        let root = object(&text, start, unreadable_settings)?;
        for key in [PROVIDER, MODEL, ENABLED] {
            unique(&root, key, unreadable_settings)?;
        }
        Ok(Self {
            raw: raw.to_owned(),
            text,
            value,
            start,
            root,
        })
    }
    /// The file as it is to be written.
    pub(crate) fn raw(&self) -> &str {
        &self.raw
    }
    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        self.value.get(key)
    }
    /// The file as read.
    pub(crate) fn value(&self) -> &Value {
        &self.value
    }
    /// Whether the file holds no key.
    pub(crate) fn is_empty(&self) -> bool {
        self.value
            .as_object()
            .is_some_and(serde_json::Map::is_empty)
    }
    /// The value of `key` as the file spells it.
    pub(crate) fn spelled(&self, key: &str) -> Option<String> {
        let member = self.root.iter().find(|m| m.key == key)?;
        Some(self.raw[member.span.clone()].to_owned())
    }
    /// The file with `key` set to the JSON `value`, or taken out with none.
    pub(crate) fn with(self, key: &str, value: Option<&str>) -> Result<Self> {
        let member = self.root.iter().find(|m| m.key == key);
        let out = match (member, value) {
            (Some(member), Some(value)) => edited(&self.raw, member.span.clone(), value),
            (Some(member), None) => {
                edited(&self.raw, cut(&self.raw, member.start..member.span.end), "")
            }
            (None, Some(value)) => {
                let (range, with) = insertion(
                    &self.raw,
                    self.start,
                    &self.root,
                    vec![(key.into(), value.into())],
                );
                edited(&self.raw, range, &with)
            }
            (None, None) => return Ok(self),
        };
        let next = Self::parse(Some(&out)).map_err(|_| unsafe_edit())?;
        let expected = value
            .map(serde_json::from_str::<Value>)
            .transpose()
            .map_err(|_| unsafe_edit())?;
        if next.get(key) != expected.as_ref() || !next.same_but(&self, key) {
            return Err(unsafe_edit());
        }
        Ok(next)
    }
    /// Whether every key but `key` holds what it does in `other`.
    fn same_but(&self, other: &Self, key: &str) -> bool {
        let strip = |value: &Value| {
            let mut value = value.clone();
            value.as_object_mut().map(|root| root.remove(key));
            value
        };
        strip(&self.value) == strip(&other.value)
    }
    /// The patterns of `enabledModels`, where it is a list.
    pub(crate) fn scope(&self) -> Option<Vec<&str>> {
        let list = self.get(ENABLED)?.as_array()?;
        Some(list.iter().filter_map(Value::as_str).collect())
    }
    /// The file with `pattern` added at the end of `enabledModels`, which has
    /// to be a list with something in it.
    pub(crate) fn with_pattern(self, pattern: &str) -> Result<Self> {
        let member = self
            .root
            .iter()
            .find(|m| m.key == ENABLED)
            .filter(|_| self.scope().is_some_and(|scope| !scope.is_empty()))
            .ok_or_else(unsafe_edit)?;
        let items = elements(&self.text, member.span.start)?;
        let last = items.last().ok_or_else(unsafe_edit)?;
        let separator = if self.raw[member.span.clone()].contains('\n') {
            format!(
                "{}{}",
                newline(&self.raw),
                line_indent(&self.raw, last.start)
            )
        } else {
            " ".into()
        };
        let quoted = serde_json::to_string(pattern).map_err(|_| unsafe_edit())?;
        let out = edited(
            &self.raw,
            last.end..last.end,
            &format!(",{separator}{quoted}"),
        );
        let next = Self::parse(Some(&out)).map_err(|_| unsafe_edit())?;
        let mut expected = self.scope().unwrap_or_default();
        expected.push(pattern);
        if next.scope() != Some(expected) || !next.same_but(&self, ENABLED) {
            return Err(unsafe_edit());
        }
        Ok(next)
    }
    /// The file with the last `pattern` taken out of `enabledModels`; as it
    /// is where the list holds none.
    pub(crate) fn without_pattern(self, pattern: &str) -> Result<Self> {
        let Some(member) = self.root.iter().find(|m| m.key == ENABLED) else {
            return Ok(self);
        };
        let Some(index) = self
            .scope()
            .and_then(|scope| scope.iter().rposition(|p| *p == pattern))
        else {
            return Ok(self);
        };
        let scope = self.scope().unwrap_or_default();
        // Patterns that are no strings are not counted in `scope`.
        let items = elements(&self.text, member.span.start)?;
        let Some(item) = items
            .iter()
            .filter(|item| serde_json::from_str::<String>(&self.text[(*item).clone()]).is_ok())
            .nth(index)
        else {
            return Err(unsafe_edit());
        };
        let out = edited(&self.raw, cut(&self.raw, item.clone()), "");
        let next = Self::parse(Some(&out)).map_err(|_| unsafe_edit())?;
        let mut expected = scope.clone();
        expected.remove(index);
        if next.scope() != Some(expected) || !next.same_but(&self, ENABLED) {
            return Err(unsafe_edit());
        }
        Ok(next)
    }
}

#[cfg(test)]
#[path = "document_tests.rs"]
mod tests;
