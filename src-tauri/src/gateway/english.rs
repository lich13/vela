//! What the gateway tells an agent is English: its own words, checked as they
//! are compiled, and what a provider said of a failure in another script,
//! said again in a sentence of the same class. The words as they came stay
//! in the gateway's log and on its pages.
use super::{
    failure_policy,
    failure_rules::Rule,
    held_stream::Call,
    relay::content_encoding,
    replay::{self, Replay, WireBody},
    reply::Said,
    response_decoder::Decoder,
    special, ClientId, Gateway,
};
use crate::events::ErrorBasis;
use bytes::Bytes;
use http_body_util::BodyExt;
use hyper::{header, HeaderMap, Response, StatusCode};
use memchr::memmem;
use serde_json::{json, Value};
use std::{borrow::Cow, io, sync::Arc};

/// Words of the gateway's own that an agent may be told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct English(Cow<'static, str>);
impl English {
    /// Checked as it is compiled, through `english!`.
    pub(super) const fn new(text: &'static str) -> Self {
        assert!(!text.is_empty() && text.is_ascii(), "not English");
        Self(Cow::Borrowed(text))
    }
    /// The words with `{}` in them made `value`, or `without` where the value
    /// is not in the Latin script itself, as a provider's name may not be.
    pub(super) fn with(self, value: &str, without: Self) -> Self {
        if foreign(value) {
            without
        } else {
            Self(Cow::Owned(self.0.replace("{}", value)))
        }
    }
    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}
/// The gateway's own words for an agent: a text that is no plain English does
/// not compile.
macro_rules! english {
    ($text:literal) => {
        const { $crate::gateway::english::English::new($text) }
    };
}
pub(super) use english;

/// A letter of a script other than Latin. The signs of mathematics, units and
/// lists that Unicode counts as letters are none.
fn foreign_letter(c: char) -> bool {
    !c.is_ascii()
        && c.is_alphabetic()
        && !matches!(
            c as u32,
            // Latin, its phonetic letters and modifiers.
            0xaa..=0x2ff
                | 0x1d00..=0x1dbf
                | 0x1e00..=0x1eff
                | 0x2071..=0x209c
                | 0x2c60..=0x2c7f
                | 0xa720..=0xa7ff
                | 0xab30..=0xab6f
                | 0xfb00..=0xfb06
                | 0xff21..=0xff5a
                // Letter-like signs, Roman numerals, letters in circles and
                // squares, and those of mathematics.
                | 0x2100..=0x2188
                | 0x24b6..=0x24e9
                | 0x1d400..=0x1d7ff
                | 0x1f130..=0x1f189
        )
}
/// A Greek letter: alone it is a sign, as in "μs" or "Δ", and beside another
/// a word.
fn greek(c: char) -> bool {
    matches!(c as u32, 0x370..=0x3ff | 0x1f00..=0x1fff)
}
/// Whether `text` holds letters of another script than Latin, written out or
/// as JSON's `\u` escapes, which a text that quotes JSON may hold.
pub(super) fn foreign(text: &str) -> bool {
    if text.is_ascii() && !text.contains("\\u") {
        return false;
    }
    let mut before = false;
    let mut letters = Unescaped { text };
    letters.any(|c| {
        let greek = greek(c);
        let beside = std::mem::replace(&mut before, greek);
        if greek {
            beside && c.is_alphabetic()
        } else {
            foreign_letter(c)
        }
    })
}
/// The characters of a text, each `\u` escape as the character it stands for.
struct Unescaped<'a> {
    text: &'a str,
}
impl Unescaped<'_> {
    /// The unit of UTF-16 an escape at the start of `text` is.
    fn unit(text: &str) -> Option<u32> {
        let digits = text.strip_prefix("\\u")?.get(..4)?;
        digits
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
            .then(|| u32::from_str_radix(digits, 16).ok())
            .flatten()
    }
}
impl Iterator for Unescaped<'_> {
    type Item = char;
    fn next(&mut self) -> Option<char> {
        if let Some(unit) = Self::unit(self.text) {
            self.text = &self.text[6..];
            let low = Self::unit(self.text).filter(|low| (0xdc00..0xe000).contains(low));
            let code = match low {
                Some(low) if (0xd800..0xdc00).contains(&unit) => {
                    self.text = &self.text[6..];
                    0x10000 + ((unit - 0xd800) << 10) + (low - 0xdc00)
                }
                _ => unit,
            };
            return Some(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER));
        }
        let c = self.text.chars().next()?;
        self.text = &self.text[c.len_utf8()..];
        Some(c)
    }
}

/// The longest error body that is read for what it says. A longer one is only
/// looked through for whether it is English.
const ERROR_LIMIT: usize = 8 * 1024 * 1024;
/// The longest event held until it is whole. No error is as long as that.
const EVENT_LIMIT: usize = 64 * 1024 * 1024;

/// What a failure of this class is called. Each sentence is of the class it
/// is for to `failure_policy` too, by which a second Vela this one is the
/// provider of reads it, and has the words pi stops or asks again by.
pub(super) fn sentence(basis: Option<ErrorBasis>) -> &'static str {
    use ErrorBasis::*;
    match basis {
        Some(Rpm) => "The provider's requests per minute limit was reached.",
        Some(Rps) => "The provider's requests per second limit was reached.",
        Some(Tpm) => "The provider's tokens per minute limit was reached.",
        Some(InputTokens) => "The provider's input tokens per minute limit was reached.",
        Some(OutputTokens) => "The provider's output tokens per minute limit was reached.",
        Some(Concurrency) => "The provider's concurrency limit was reached.",
        Some(Acceleration) => "The traffic increased too quickly for the provider.",
        Some(SpendingRate) => "The provider's spending rate limit was reached.",
        Some(UsageLimit) => "The provider's usage limit was reached (usage_limit).",
        Some(UnknownRateLimit | RiskControl | LimitRetry) => {
            "The provider's rate limit was reached."
        }
        Some(Capacity) => "The provider is overloaded.",
        Some(QuotaExhausted) => {
            "Quota exceeded: the provider reports its budget limit exceeded for the period."
        }
        Some(Billing) => "The provider has an insufficient balance; check its billing.",
        Some(Authentication) => "The provider refused the key it was sent: invalid credentials.",
        Some(Permission) => "The provider refused access: its project has been denied access.",
        Some(ModelUnavailable) => "The requested model is not available from this provider.",
        Some(RequestTooLarge) => "Request too large for the provider.",
        Some(SafetyRejection) => "The provider refused the request under its content policy.",
        Some(ServiceError) => "The provider had a server error while it answered the request.",
        Some(InvalidRequest) => "The provider refused the request as invalid.",
        Some(Unsupported | SearchSkipped | Unknown) | None => "The provider refused the request.",
    }
}
/// An error text in another script, in English: what the text itself says
/// where it says it in words `failure_policy` knows and `by_text` asks for
/// it, else what the whole error is.
fn word(text: &str, basis: Option<ErrorBasis>, by_text: bool) -> String {
    if let Ok(mut inner @ (Value::Object(_) | Value::Array(_))) = serde_json::from_str(text.trim())
    {
        reword(&mut inner, &|text| word(text, basis, by_text));
        return inner.to_string();
    }
    if super::compaction::incompatible(&json!({ "message": text })) {
        return "The encrypted content could not be verified by the provider.".into();
    }
    let kind = by_text
        .then(|| failure_policy::message_kind(text))
        .flatten()
        .or(basis);
    let mut said = match special::tool_model(text) {
        // Which tool a relay lacks is told by the model it names.
        Some(model) if kind == Some(ErrorBasis::ModelUnavailable) => {
            format!("The requested model {model} is not available from this provider.")
        }
        _ => sentence(kind).to_owned(),
    };
    if failure_policy::names_account(text)
        && kind.is_some_and(|kind| failure_policy::default_scope(kind).is_none())
    {
        said.push_str(" It is a limit or fault of the provider's account.");
    }
    said
}
/// Puts every text of `value` in another script into English.
fn reword(value: &mut Value, word: &dyn Fn(&str) -> String) {
    match value {
        Value::String(text) if foreign(text) => *text = word(text),
        Value::Array(items) => items.iter_mut().for_each(|item| reword(item, word)),
        Value::Object(object) => {
            let names: Vec<_> = object
                .keys()
                .filter(|name| foreign(name))
                .cloned()
                .collect();
            for name in names {
                let held = object.remove(&name).unwrap_or_default();
                object.entry("message").or_insert(held);
            }
            object.values_mut().for_each(|held| reword(held, word));
        }
        _ => {}
    }
}
/// Whether `test` holds for a text of `value`, or the name of one.
fn any_text(value: &Value, test: &dyn Fn(&str) -> bool) -> bool {
    match value {
        Value::String(text) => test(text),
        Value::Array(items) => items.iter().any(|item| any_text(item, test)),
        Value::Object(object) => object
            .iter()
            .any(|(name, held)| test(name) || any_text(held, test)),
        _ => false,
    }
}
/// A list of models, or one of them, as an agent is given it: a name or a
/// description in another script gives way to the id, which it is asked for
/// by and which stays in whatever script it is.
pub(super) fn models(listed: &mut Value) {
    fn named(item: &mut Value, of: &str) {
        match item {
            Value::Array(items) => items.iter_mut().for_each(|item| named(item, of)),
            Value::Object(object) => {
                let text = |name| object.get(name).and_then(Value::as_str);
                let id = ["slug", "effort", "id"].into_iter().find_map(text);
                // Where nothing else names a model it is asked for by its
                // name, as in Gemini's list.
                let by_name = id.is_none() && of.is_empty();
                let name = text("name").filter(|name| by_name || !foreign(name));
                let id = id.or(name).unwrap_or(of);
                let id = id.strip_prefix("models/").unwrap_or(id).to_owned();
                for (name, held) in object {
                    let says = matches!(
                        name.as_str(),
                        "name" | "display_name" | "displayName" | "description"
                    );
                    let asked_for = by_name && name == "name";
                    if says && !asked_for && held.as_str().is_some_and(foreign) {
                        *held = id.as_str().into();
                    }
                    named(held, &id);
                }
            }
            _ => {}
        }
    }
    named(listed, "");
}
/// The members in which an envelope that is an error itself says it, where it
/// may repeat what the model wrote or the request asked.
const SAID: [&str; 11] = [
    "message",
    "msg",
    "detail",
    "details",
    "reason",
    "code",
    "type",
    "param",
    "errorKey",
    "errorMessage",
    "description",
];
/// Whether `value`, which is an error itself, may hold more than that.
fn repeats(value: &Value) -> bool {
    let is = |name: &str, said: &str| value.get(name).is_some_and(|held| held == said);
    is("type", "response.failed")
        || is("status", "failed")
        || [
            "input",
            "instructions",
            "output",
            "content",
            "delta",
            "choices",
            "candidates",
        ]
        .iter()
        .any(|name| value.get(*name).is_some())
}
/// Where an event, or an answer sent as a success, says an error, as JSON
/// pointers: at `error`, which the classification found, and wherever else.
/// What the model wrote, a tool gave or the request asked, which the same
/// object may repeat, is at none of them.
fn places(value: &Value, error: &str) -> Vec<String> {
    fn find(value: &Value, at: &str, error: &str, depth: usize, found: &mut Vec<String>) {
        if depth > 5 {
            return;
        }
        if value
            .get("error")
            .is_some_and(|error| !error.is_null() && *error != Value::Bool(false))
        {
            found.push(format!("{at}/error"));
        }
        let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
        if at == error
            || failure_policy::names_error(kind)
            || value.get("success") == Some(&Value::Bool(false))
            || value.get("status").is_some_and(|status| status == "failed")
            || failure_policy::envelope(value, false, 0)
                .is_some_and(|error| std::ptr::eq(error, value))
        {
            let all = !repeats(value);
            let members = value.as_object().into_iter().flatten();
            let said = members.filter(|(name, held)| match name.as_str() {
                // Looked at below, or above.
                "response" | "data" | "result" if held.is_object() => false,
                "error" | "model" | "id" => false,
                name => all || SAID.contains(&name),
            });
            found.extend(
                said.map(|(name, _)| {
                    format!("{at}/{}", name.replace('~', "~0").replace('/', "~1"))
                }),
            );
        }
        for name in ["response", "data", "result"] {
            if let Some(inner) = value.get(name).filter(|inner| inner.is_object()) {
                find(inner, &format!("{at}/{name}"), error, depth + 1, found);
            }
        }
    }
    let mut found = Vec::new();
    find(value, "", error, 0, &mut found);
    found
}
/// Where the error `failure_policy::envelope` finds in `value` stands.
fn error_place(value: &Value) -> Option<String> {
    let error = failure_policy::envelope(value, false, 0)?;
    fn find(value: &Value, at: String, error: &Value) -> Option<String> {
        if std::ptr::eq(value, error) {
            return Some(at);
        }
        ["error", "response", "data", "result"]
            .iter()
            .find_map(|name| find(value.get(name)?, format!("{at}/{name}"), error))
    }
    find(value, String::new(), error)
}

/// The words by which an error the classification has as a request too large
/// is one of a conversation longer than the model's context, and not of a
/// body or an answer.
// words: off
const OVERFLOWS: [&str; 6] = [
    "context_length_exceeded",
    "maximum context length",
    "maximum prompt length",
    "prompt is too long",
    "exceed context limit",
    "上下文长度超限",
];
// words: on
fn overflowed(basis: Option<ErrorBasis>, error: &Value) -> bool {
    basis == Some(ErrorBasis::RequestTooLarge)
        && any_text(error, &|text| {
            let text = text.to_lowercase();
            OVERFLOWS.iter().any(|words| text.contains(words))
                || (text.contains("context window") && text.contains("exceed"))
        })
}
/// How each protocol's own service says that a conversation is too long,
/// which its clients compact it at.
fn overflow(call: Call) -> &'static str {
    match call {
        Call::Messages => {
            "prompt is too long: the conversation exceeds the context window of this model"
        }
        Call::Responses => {
            "Your input exceeds the context window of this model. Please adjust your input and try again."
        }
        Call::Chat => {
            "The messages exceed this model's maximum context length. Please reduce the length of the messages."
        }
        Call::Gemini => {
            "The input token count exceeds the maximum number of tokens allowed in this model's context window."
        }
    }
}

/// How an error was heard: the status and headers of the answer it is the
/// body of, or no status where it came inside an answer sent as a success.
#[derive(Clone, Copy)]
struct Heard<'a> {
    status: Option<u16>,
    headers: &'a HeaderMap,
}
impl Heard<'_> {
    fn class(self, value: &Value, rules: &[Rule]) -> Option<ErrorBasis> {
        let (details, _) = match self.status {
            Some(status) => {
                failure_policy::http_value_with_rules(status, self.headers, value, rules)
            }
            None => failure_policy::details_with_headers(value, self.headers, rules),
        };
        details.error_basis
    }
}

/// Who an error is told to: the client that reads it, the protocol it asked
/// in, and the user's own rules, which say of what class a provider's words
/// are.
#[derive(Clone)]
pub(super) struct Audience {
    client: ClientId,
    call: Call,
    rules: Arc<[Rule]>,
}
impl Audience {
    pub(super) fn new(client: ClientId, path: &str, rules: Arc<[Rule]>) -> Self {
        Self {
            client,
            call: Call::spoken(path),
            rules,
        }
    }
    /// Whether the client knows an overflow said in English for one, in the
    /// answer it is said in: Codex by its code alone, which it reads of a 400
    /// and of an event, and Claude Code by words that a server's error would
    /// have it ask again at.
    fn knows(&self, status: Option<u16>, error: &Value) -> bool {
        match (self.client, self.call) {
            (ClientId::Codex, Call::Responses) => {
                status.is_none_or(|status| status == 400)
                    && error
                        .get("code")
                        .is_some_and(|code| code == "context_length_exceeded")
            }
            (ClientId::Claude, Call::Messages) => {
                status.is_none_or(|status| matches!(status, 400 | 413))
            }
            _ => true,
        }
    }
    /// The words of an overflow: the provider's own where they are English.
    fn overflow_words(&self, error: &Value) -> String {
        error
            .get("message")
            .and_then(Value::as_str)
            .filter(|message| !message.is_empty() && !foreign(message))
            .unwrap_or(overflow(self.call))
            .to_owned()
    }
    /// `value` with what is said at `places` in another script in English.
    fn reworded(&self, heard: Heard<'_>, value: &Value, places: &[String]) -> Value {
        let basis = heard.class(value, &self.rules);
        let worded = |by_text| {
            let mut worded = value.clone();
            for place in places {
                if let Some(said) = worded.pointer_mut(place) {
                    reword(said, &|text| word(text, basis, by_text));
                }
            }
            worded
        };
        // What each text says itself keeps more of the error. Where a code, a
        // rule of the user's or another text has it of another class, that
        // class is what every text is given.
        let own = worded(true);
        if heard.class(&own, &[]) == basis {
            own
        } else {
            worded(false)
        }
    }
    /// The body of an answer with an error status as the client is told it,
    /// with its status and type, or `None` where it can go as it came.
    fn body(
        &self,
        status: StatusCode,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Option<(StatusCode, &'static str, Vec<u8>)> {
        const JSON: &str = "application/json";
        const TEXT: &str = "text/plain; charset=utf-8";
        let heard = Heard {
            status: Some(status.as_u16()),
            headers,
        };
        let Ok(text) = std::str::from_utf8(body) else {
            let said = sentence(heard.class(&Value::Null, &self.rules));
            return Some((status, TEXT, said.into()));
        };
        let parsed = serde_json::from_str::<Value>(text).ok();
        let json = parsed.is_some();
        let value = parsed.unwrap_or_else(|| Value::String(text.into()));
        let foreign = any_text(&value, &foreign);
        let error = failure_policy::envelope(&value, true, 0).unwrap_or(&value);
        if overflowed(heard.class(&value, &self.rules), error)
            && (foreign || !self.knows(heard.status, error))
        {
            let told = self.overflowing(&self.overflow_words(error));
            return Some((StatusCode::BAD_REQUEST, JSON, told.to_string().into()));
        }
        if !foreign {
            return None;
        }
        let told = self.reworded(heard, &value, &[String::new()]);
        Some(match &told {
            Value::String(text) if !json => (status, TEXT, text.clone().into()),
            told => (status, JSON, told.to_string().into()),
        })
    }
    /// The body of an overflow, with OpenAI's code for one where the client
    /// reads that.
    fn overflowing(&self, message: &str) -> Value {
        let mut told = self.call.answer(400, None, message);
        if matches!(self.call, Call::Responses | Call::Chat) {
            told["error"]["code"] = "context_length_exceeded".into();
        }
        told
    }
    /// The data of an event, or an answer sent as a success, with the error
    /// it says in English, or `None` where it can go as it came. `name` is
    /// the event's, which stands for a type the data does not give and has a
    /// text for the error's own, as in the gateway's reading of the stream.
    fn event(&self, name: &str, data: &[u8]) -> Option<Vec<u8>> {
        let mut value = serde_json::from_slice::<Value>(data).ok();
        let error = failure_policy::names_error(name);
        if error && !value.as_ref().is_some_and(Value::is_object) {
            let text = std::str::from_utf8(data)
                .ok()
                .filter(|text| foreign(text))?;
            let json = value.is_some();
            let error = json!({"type": "error", "message": value.unwrap_or(text.into())});
            return Some(match self.value(&error, true)?["message"].take() {
                Value::String(text) if !json => text.into(),
                told => told.to_string().into(),
            });
        }
        let value = value.as_mut()?;
        let named = !name.is_empty() && value.get("type").is_none();
        if let Some(object) = value.as_object_mut().filter(|_| named) {
            object.insert("type".into(), name.into());
        }
        let mut told = self.value(value, error)?;
        if named && told["type"] == name {
            told.as_object_mut()?.remove("type");
        }
        Some(told.to_string().into())
    }
    /// `event`, of what the data is: where nothing in it says an error, an
    /// `error` by its event's name is one itself.
    fn value(&self, value: &Value, error: bool) -> Option<Value> {
        let at = error_place(value).or(error.then(String::new))?;
        let headers = HeaderMap::new();
        let heard = Heard {
            status: None,
            headers: &headers,
        };
        let places = places(value, &at);
        let foreign = places
            .iter()
            .any(|at| any_text(value.pointer(at).unwrap_or(&Value::Null), &foreign));
        let error = value.pointer(&at).unwrap_or(value);
        let overflow = overflowed(heard.class(value, &self.rules), error)
            && (foreign || !self.knows(None, error));
        if !foreign && !overflow {
            return None;
        }
        let message = self.overflow_words(error);
        let mut told = self.reworded(heard, value, &places);
        if overflow {
            let error = told.pointer_mut(&at)?;
            if !error.is_object() {
                *error = json!({});
            }
            error["message"] = message.into();
            match self.call {
                Call::Messages => error["type"] = "invalid_request_error".into(),
                Call::Responses | Call::Chat => error["code"] = "context_length_exceeded".into(),
                Call::Gemini => {
                    error["code"] = 400.into();
                    error["status"] = "INVALID_ARGUMENT".into();
                }
            }
        }
        Some(told)
    }
    /// A message of a WebSocket's that says an error, in English. A provider
    /// that refused the handshake is quoted in one: its answer is no event,
    /// and all of it is the error.
    pub(super) fn message(&self, data: &[u8]) -> Option<Vec<u8>> {
        if marked(data) {
            if let Some(told) = self.event("", data) {
                return Some(told);
            }
        }
        if (data.is_ascii() && memmem::find(data, b"\\u").is_none())
            || memmem::find(data, b"\"type\"").is_some()
        {
            return None;
        }
        let headers = HeaderMap::new();
        self.body(StatusCode::BAD_REQUEST, &headers, data)
            .map(|(_, _, told)| told)
    }
    /// Why a WebSocket is closed, in English.
    pub(super) fn reason(&self, reason: &str) -> Option<String> {
        let headers = HeaderMap::new();
        let heard = Heard {
            status: Some(400),
            headers: &headers,
        };
        foreign(reason).then(|| {
            word(
                reason,
                heard.class(&Value::String(reason.into()), &self.rules),
                true,
            )
        })
    }
}

/// A cheap look at whether `bytes` may say an error: a member or a type of
/// that name, an event named for one, the state of a failed response, or a
/// code beside no more than a message. Most of what a model streams has none
/// of them, and is never parsed.
fn marked(bytes: &[u8]) -> bool {
    memmem::find_iter(bytes, b"error\"").any(|at| {
        let unset = bytes[at + 6..]
            .trim_ascii_start()
            .strip_prefix(b":")
            .map(<[u8]>::trim_ascii_start)
            .is_some_and(|held| held.starts_with(b"null") || held.starts_with(b"false"));
        !(bytes[..at].ends_with(b"\"") && unset)
    }) || memmem::find_iter(bytes, b"event:").any(|at| {
        let line = lines(&bytes[at + 6..]).next().unwrap_or_default();
        failure_policy::names_error(event_name(line))
    }) || [&b"failed\""[..], b"\"success\"", b"\"code\""]
        .iter()
        .any(|mark| memmem::find(bytes, mark).is_some())
}

/// What an error body says, as it comes out of its encoding: all of it up to
/// `ERROR_LIMIT`, and of a longer one whether it says anything in another
/// script.
#[derive(Default)]
struct Text {
    held: Vec<u8>,
    long: bool,
    foreign: bool,
}
impl Text {
    /// Looks through what is held and lets go of it, but for as much of its
    /// end as may be the start of a letter or of its escapes.
    fn look(&mut self) {
        let (text, whole) = match std::str::from_utf8(&self.held) {
            Ok(text) => (text, true),
            Err(error) => (
                std::str::from_utf8(&self.held[..error.valid_up_to()]).unwrap_or_default(),
                error.error_len().is_none(),
            ),
        };
        self.foreign |= !whole || foreign(text);
        let kept = text.floor_char_boundary(text.len().saturating_sub(r"\ud842\udfb".len()));
        self.held.drain(..kept);
    }
    /// The body to tell the client of, or `None` for a long one in English.
    fn told(mut self) -> Option<Vec<u8>> {
        if !self.long {
            return Some(self.held);
        }
        self.look();
        self.foreign.then(|| UNREADABLE.into())
    }
}
impl io::Write for Text {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.held.extend_from_slice(data);
        if self.held.len() > ERROR_LIMIT {
            self.long = true;
            self.look();
        }
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
/// The answer with an error status as `client` is told it: the bytes and
/// headers it came with where they are in the Latin script. The gateway's
/// own errors are English already.
pub(super) async fn told(
    gateway: &Gateway,
    client: ClientId,
    path: &str,
    response: Response<WireBody>,
) -> Response<WireBody> {
    if response.status().as_u16() < 400 || response.extensions().get::<Said>().is_some() {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    // A server may word the status line itself, and a header.
    if parts
        .extensions
        .get::<hyper::ext::ReasonPhrase>()
        .is_some_and(|reason| !reason.as_bytes().is_ascii())
    {
        parts.extensions.remove::<hyper::ext::ReasonPhrase>();
    }
    let worded: Vec<_> = parts
        .headers
        .iter()
        .filter(|(_, value)| {
            !value.as_bytes().is_ascii()
                && std::str::from_utf8(value.as_bytes()).map_or(true, foreign)
        })
        .map(|(name, _)| name.clone())
        .collect();
    for name in worded {
        parts.headers.remove(name);
    }
    let encoding = content_encoding(&parts.headers).unwrap_or("");
    let (mut decoder, unsupported) = Decoder::new(Text::default(), encoding);
    let mut readable = !unsupported;
    let body = body.map_err(io::Error::other).boxed_unsync();
    let captured = Replay::capture_observed(body, &gateway.0.spool, None, |data| {
        readable = readable && decoder.feed(data).is_ok();
    })
    .await;
    // One that was cut off is read as far as it came.
    let ended = decoder.flush().and_then(|()| decoder.finish()).is_ok();
    let text = std::mem::take(decoder.sink());
    readable &= ended || text.long || !text.held.is_empty();
    let body = captured.ok().filter(|_| readable);
    let said = if body.is_some() {
        text.told()
    } else {
        Some(UNREADABLE.into())
    };
    let told = said.and_then(|said| {
        // Copied, so that no other request waits for the state meanwhile.
        let rules = gateway.request_state().store.settings.custom_failure_rules[..].into();
        Audience::new(client, path, rules).body(parts.status, &parts.headers, &said)
    });
    let Some((status, kind, told)) = told else {
        let body = body.map_or_else(replay::empty, |body| body.body());
        return Response::from_parts(parts, body);
    };
    if status != parts.status {
        parts.status = status;
        parts.extensions.remove::<hyper::ext::ReasonPhrase>();
        parts.headers.remove(header::RETRY_AFTER);
    }
    unsized_and_plain(&mut parts.headers);
    parts
        .headers
        .insert(header::CONTENT_TYPE, header::HeaderValue::from_static(kind));
    Response::from_parts(parts, replay::full(told))
}
/// Stands for a body that cannot be read: it is no text in any script.
const UNREADABLE: &[u8] = b"\xff";
/// The headers no longer say how long the body is and how it is encoded,
/// which is sent decoded and may be changed.
pub(super) fn unsized_and_plain(headers: &mut HeaderMap) {
    headers.remove(header::CONTENT_LENGTH);
    headers.remove(header::CONTENT_ENCODING);
}

/// The body of an accepted answer on its way to the client, with the errors
/// said in it in English. An event is let go once it is whole, which is when
/// the gateway's own reading of the stream takes note of it.
pub(super) struct Filter {
    audience: Audience,
    decoder: Decoder<Vec<u8>>,
    body: Body,
    /// What came of an event that is not whole yet.
    held: Vec<u8>,
    /// Where the last line of `held` starts.
    line: usize,
    /// How much of `held` was looked through for that line's end.
    seen: usize,
}
/// What the body of an accepted answer is. All but the events are read whole.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Body {
    Events,
    /// A failure sent as a success.
    Failure,
    /// A provider's own list of its models.
    Models,
}
impl Filter {
    /// `None` for an encoding the gateway cannot read, which goes as it came.
    pub(super) fn new(audience: Audience, encoding: &str, body: Body) -> Option<Self> {
        let (decoder, unsupported) = Decoder::new(Vec::new(), encoding);
        (!unsupported).then_some(Self {
            audience,
            decoder,
            body,
            held: Vec::new(),
            line: 0,
            seen: 0,
        })
    }
    /// What can be sent of the body now that `data` came.
    pub(super) fn feed(&mut self, data: Bytes) -> io::Result<Bytes> {
        let data = if matches!(self.decoder, Decoder::Plain(_)) {
            data
        } else {
            self.decoder.feed(&data)?;
            self.decoder.flush()?;
            std::mem::take(self.decoder.sink()).into()
        };
        if self.body != Body::Events {
            self.held.extend_from_slice(&data);
            return Ok(if self.held.len() > EVENT_LIMIT {
                std::mem::take(&mut self.held).into()
            } else {
                Bytes::new()
            });
        }
        if self.held.is_empty() {
            // Whole events go on without a copy.
            let ready = self.ready(&data);
            self.held = data[ready..].to_vec();
            return Ok(self.events(data.slice(..ready)));
        }
        self.held.extend_from_slice(&data);
        let mut held = std::mem::take(&mut self.held);
        let ready = self.ready(&held);
        if ready > 0 {
            self.held = held.split_off(ready);
            return Ok(self.events(held.into()));
        }
        if held.len() > EVENT_LIMIT {
            (self.line, self.seen) = (0, 0);
            return Ok(held.into());
        }
        self.held = held;
        Ok(Bytes::new())
    }
    /// How much of `data` is whole events, comments and blank lines. A line
    /// that ends in a carriage return is not over until what follows shows
    /// whether a line feed is part of its end. `line` and `seen` are left as
    /// they are of what stays.
    fn ready(&mut self, data: &[u8]) -> usize {
        let mut ready = 0;
        loop {
            let end = memchr::memchr2(b'\r', b'\n', &data[self.seen..]);
            self.seen = end.map_or(data.len(), |end| self.seen + end);
            let end = self.seen;
            let next = match (data.get(end), data.get(end + 1)) {
                (None, _) | (Some(b'\r'), None) => break,
                (Some(b'\r'), Some(b'\n')) => end + 2,
                _ => end + 1,
            };
            let comment = ready == self.line && data[self.line] == b':';
            if end == self.line || comment {
                ready = next;
            }
            (self.line, self.seen) = (next, next);
        }
        self.line -= ready;
        self.seen -= ready;
        ready
    }
    /// What is still held, once no more comes: an answer read whole, or an
    /// event cut off, which goes as it came unless it began to say an error
    /// in another script.
    pub(super) fn rest(&mut self) -> Bytes {
        if self.decoder.finish().is_ok() {
            let last = std::mem::take(self.decoder.sink());
            self.held.extend(last);
        }
        (self.line, self.seen) = (0, 0);
        let held = Bytes::from(std::mem::take(&mut self.held));
        match self.body {
            Body::Events => {}
            Body::Failure => return self.audience.event("", &held).map_or(held, Bytes::from),
            Body::Models => {
                let Ok(value) = serde_json::from_slice::<Value>(&held) else {
                    return held;
                };
                let mut told = value.clone();
                models(&mut told);
                return if told == value {
                    held
                } else {
                    told.to_string().into()
                };
            }
        }
        let told = self.events(held);
        let cut = |event: &[u8]| serde_json::from_slice::<Value>(&said(event).1).is_err();
        if marked(&told) && std::str::from_utf8(&told).map_or(true, foreign) && cut(&told) {
            return Bytes::new();
        }
        told
    }
    /// Whole events with the errors among them in English.
    fn events(&self, data: Bytes) -> Bytes {
        if !marked(&data) {
            return data;
        }
        let mut told: Option<Vec<u8>> = None;
        let mut start = 0;
        while start < data.len() {
            let end = event_end(&data[start..]) + start;
            let event = &data[start..end];
            match marked(event).then(|| self.one(event)).flatten() {
                Some(event) => told
                    .get_or_insert_with(|| data[..start].to_vec())
                    .extend(event),
                None => {
                    if let Some(told) = &mut told {
                        told.extend_from_slice(event);
                    }
                }
            }
            start = end;
        }
        told.map_or(data, Bytes::from)
    }
    /// One event with its error in English, or `None` where it says none
    /// that has to be: its other lines are kept, and its data is one line.
    fn one(&self, event: &[u8]) -> Option<Vec<u8>> {
        let (name, data) = said(event);
        let mut told = Some(self.audience.event(name, &data)?);
        let mut out = Vec::with_capacity(event.len());
        for line in lines(event) {
            let Some((b"data", _)) = field(line) else {
                out.extend_from_slice(line);
                continue;
            };
            if let Some(told) = told.take() {
                if line.starts_with(b"data") {
                    out.extend_from_slice(b"data: ");
                }
                out.extend(told);
                let end = line.trim_ascii_end().len();
                out.extend_from_slice(&line[end..]);
            }
        }
        Some(out)
    }
}
/// The name of an event and its data.
fn said(event: &[u8]) -> (&str, Vec<u8>) {
    let (mut name, mut data) = ("", Vec::new());
    for line in lines(event) {
        match field(line) {
            Some((b"data", value)) => {
                if !data.is_empty() {
                    data.push(b'\n');
                }
                data.extend_from_slice(value);
            }
            Some((b"event", value)) => name = event_name(value),
            _ => {}
        }
    }
    (name, data)
}
/// What the line that names an event calls it.
fn event_name(value: &[u8]) -> &str {
    std::str::from_utf8(value).unwrap_or_default().trim()
}
/// The lines of an event, each with what ends it.
fn lines(event: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = event;
    std::iter::from_fn(move || {
        let end = memchr::memchr2(b'\r', b'\n', rest).map_or(rest.len(), |end| {
            end + 1 + usize::from(rest[end..].starts_with(b"\r\n"))
        });
        let (line, left) = rest.split_at(end);
        rest = left;
        (!line.is_empty()).then_some(line)
    })
}
/// Where the first event of `data` ends, its blank line with it.
fn event_end(data: &[u8]) -> usize {
    let mut end = 0;
    for line in lines(data) {
        end += line.len();
        if matches!(line, b"\n" | b"\r" | b"\r\n") {
            break;
        }
    }
    end
}
/// A line's field and its value. A relay that fails after it began the
/// stream writes its error into it unframed, which reads as data.
fn field(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if line.starts_with(b"{") {
        return Some((b"data", line));
    }
    let colon = memchr::memchr(b':', line)?;
    let value = &line[colon + 1..];
    Some((&line[..colon], value.strip_prefix(b" ").unwrap_or(value)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn letters_of_another_script_are_told_from_signs_and_accents() {
        for text in [
            "余额不足",
            "limit reached 额度",
            "エラー",
            "ー",
            "오류",
            "Ошибка сервера",
            "σφάλμα",
            "خطأ",
            "ข้อผิดพลาด",
            r"{\u4f59\u989d}",
            r"\uD842\uDFB7",
            "𠮷",
        ] {
            assert!(foreign(text), "{text}");
        }
        for text in [
            "",
            "rate limit reached",
            "It’s “over” — wait… · 3 × 4 ≥ 5",
            "déjà vu, Übergröße, señor, ı, ß, ﬁ",
            "12 μs, Δ 3, π r²",
            "ℹ️ 🚫 ① Ⅳ ㎡ 𝑥",
            r"\u2014 \ud83d\ude00 C:\users",
            "，。！？：",
        ] {
            assert!(!foreign(text), "{text}");
        }
    }

    /// A letter of a long text, or an escape of one, may come cut in two where
    /// what was read so far is let go of.
    #[test]
    fn a_long_text_is_looked_through_across_its_pieces() {
        let said = |words: &str, cut: usize| {
            let mut text = Text::default();
            text.write_all(&vec![b'x'; ERROR_LIMIT + 1 - cut]).unwrap();
            for piece in [&words.as_bytes()[..cut], &words.as_bytes()[cut..]] {
                text.write_all(piece).unwrap();
            }
            assert!(text.held.len() < 64);
            text.told()
        };
        for words in ["余", r"\u4f59", r"\ud842\udfb7"] {
            for cut in 1..words.len() {
                assert!(said(words, cut).is_some(), "{words} at {cut}");
            }
        }
        assert_eq!(said("—", 1), None);
        assert_eq!(said(r"\ud83d\ude00", 6), None);
    }

    /// However long an event is, what came of it is neither moved nor looked
    /// through again until its end comes.
    #[test]
    fn a_long_event_is_held_in_place_while_it_comes() {
        let audience = Audience::new(ClientId::Codex, "/v1/responses", Vec::new().into());
        let mut filter = Filter::new(audience, "", Body::Events).unwrap();
        let mut told = filter.feed("data: {\"delta\":\"".into()).unwrap().len();
        filter.held.reserve(1 << 20);
        let at = filter.held.as_ptr();
        for _ in 0..64 {
            told += filter.feed(vec![b'x'; 4096].into()).unwrap().len();
            assert_eq!(filter.held.as_ptr(), at);
            assert_eq!(filter.seen, filter.held.len());
        }
        assert_eq!(told, 0);
        // A line's end may come cut in two.
        assert!(filter.feed("\"}\r".into()).unwrap().is_empty());
        assert_eq!(filter.seen, filter.held.len() - 1);
        assert!(filter.feed("\n\r".into()).unwrap().is_empty());
        let event = filter.feed("\ndata: ".into()).unwrap();
        assert_eq!(event.len(), 16 + 64 * 4096 + 2 + 4);
        assert_eq!(filter.held, b"data: ");
    }

    #[test]
    fn a_name_in_another_script_is_left_out_of_what_is_told() {
        let told = |name| {
            english!("The list of {} could not be read.")
                .with(name, english!("A provider's list could not be read."))
        };
        assert_eq!(
            told("Relay-1").as_str(),
            "The list of Relay-1 could not be read."
        );
        assert_eq!(
            told("中转站").as_str(),
            "A provider's list could not be read."
        );
    }
}
