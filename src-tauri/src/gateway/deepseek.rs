//! What DeepSeek serves beside its models that DeepSeek Harness asks of the
//! gateway: text read off a document or image (OCR), speech written down
//! (ASR) and spoken (TTS), and files kept for its conversations, among them
//! a document parsed into text as it is uploaded.
//!
//! Each is a call of one of a provider's abilities (`super::ability`), and a
//! request of a kind of its own, apart from DSH's web tools: how much of its
//! body is read, what shows it was served, what it is charged by and whether
//! it may be sent twice are its own (`App`). A file is the provider's it was
//! uploaded to (`super::resources`), and is asked for nowhere else.
//!
//! A provider at the host of DeepSeek's own API is known for what that
//! serves (`serves`), and one is made of DeepSeek's key for a client with
//! what it takes over there already set (`defaults`).
use super::{
    dsh,
    model::{Ability, Delegate, Edit, KeySource, ProviderCopy, EFFORT_NONE},
    provider_protocol::{Connection, MessagesAuth, Protocol},
    ClientId,
};
use crate::{
    errors::code,
    storage::{self, AppError},
    usage::model::Operation,
};
use hyper::Method;
use serde::{de, Deserialize, Deserializer};
use std::path::Path;

/// The host of DeepSeek's own API.
pub(super) const HOST: &str = "api.deepseek.com";
/// Where DSH's own route to DeepSeek goes.
pub(super) const BASE: &str = "https://api.deepseek.com";
/// Whether `base` is an address of DeepSeek's own API, whichever of its
/// protocols the path is of.
pub(super) fn official(base: &str) -> bool {
    url::Url::parse(base).is_ok_and(|u| u.host_str() == Some(HOST))
}
/// Whether what is sent to `base` reaches DeepSeek's own API and nothing else,
/// and only over TLS: the one place a key followed from DSH is sent to.
pub(super) fn own_origin(base: &str) -> bool {
    #[cfg(test)]
    if STAND_INS
        .lock()
        .iter()
        .any(|stand_in| base.starts_with(stand_in.as_str()))
    {
        return true;
    }
    url::Url::parse(base).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some(HOST)
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
    })
}
/// Loopback servers that stand in for DeepSeek's own API in tests.
#[cfg(test)]
pub(super) static STAND_INS: parking_lot::Mutex<Vec<String>> = parking_lot::Mutex::new(vec![]);
/// Where DeepSeek's own API is asked for what is of the key and not of a
/// protocol, its models and its balance, by a provider reached at `base`
/// in any of its protocols: `path` at the host itself. `None` where `base`
/// is not an address of DeepSeek's.
pub(super) fn beside_protocols(base: &str, path: &str) -> Option<url::Url> {
    let mut url = url::Url::parse(base).ok()?;
    (url.host_str() == Some(HOST)).then(|| {
        url.set_path(path);
        url
    })
}
/// The models of DeepSeek's own API, which a provider made of its key is
/// kept to.
pub(super) const MODELS: [&str; 2] = [dsh::models::FLASH, dsh::models::PRO];
/// DeepSeek Harness's models each served as the model of that name, as
/// DeepSeek's own API has them.
pub(super) fn own_models() -> dsh::ModelMapping {
    dsh::ModelMapping(
        MODELS
            .iter()
            .map(|model| ((*model).to_owned(), Some((*model).to_owned())))
            .collect(),
    )
}

/// What a provider made of DeepSeek's key is for one client until its form
/// says otherwise: where it is reached and how, what of the queue it is,
/// and what it takes over, on which model and at which effort.
pub(super) struct Defaults {
    pub(super) base_url: &'static str,
    pub(super) connection: Connection,
    pub(super) queued: bool,
    /// Kept to what it takes over, and out of the conversations.
    pub(super) special_only: bool,
    pub(super) models: &'static [&'static str],
    /// Zero for no limit, each.
    pub(super) max_concurrency: u32,
    pub(super) max_rpm: u32,
    pub(super) delegate: Delegate,
}
/// The name such a provider is given where none is asked for.
pub(super) const NAME: &str = "DeepSeek";
/// What a provider made of DeepSeek's key is for `client`, every setting of
/// it in this one place; `None` for a client DeepSeek's API speaks no
/// protocol of.
pub(super) fn defaults(client: ClientId) -> Option<Defaults> {
    const OPENAI: &str = "https://api.deepseek.com/v1";
    const ANTHROPIC: &str = "https://api.deepseek.com/anthropic";
    let flash = || Some(dsh::models::FLASH.to_owned());
    let pro = || Some(dsh::models::PRO.to_owned());
    // Whatever it takes over runs without thinking.
    let none = || Some(EFFORT_NONE.to_owned());
    let (base_url, protocol, messages_auth, delegate) = match client {
        // DeepSeek has no endpoint that compacts a conversation, and of its
        // two models only the larger runs a search asked of a response.
        ClientId::Codex => (
            OPENAI,
            Protocol::Responses,
            None,
            Delegate {
                auxiliary: true,
                auxiliary_model: flash(),
                auxiliary_effort: none(),
                auxiliary_skips_review: true,
                web_search: true,
                web_search_model: pro(),
                web_search_effort: none(),
                ..Delegate::default()
            },
        ),
        ClientId::Claude => (
            ANTHROPIC,
            Protocol::Messages,
            Some(MessagesAuth::Bearer),
            Delegate {
                compaction: true,
                compaction_model: flash(),
                compaction_effort: none(),
                auxiliary: true,
                auxiliary_model: flash(),
                auxiliary_effort: none(),
                web_search: true,
                web_search_model: flash(),
                web_search_effort: none(),
                ..Delegate::default()
            },
        ),
        ClientId::Grok => (
            OPENAI,
            Protocol::Responses,
            None,
            Delegate {
                web_search: true,
                web_search_model: pro(),
                web_search_effort: none(),
                ..Delegate::default()
            },
        ),
        // Its two tools of the web are run on no model.
        ClientId::Dsh => (
            OPENAI,
            Protocol::ChatCompletions,
            None,
            Delegate {
                web_search: true,
                web_fetch: true,
                ..Delegate::default()
            },
        ),
        ClientId::Agy | ClientId::Pi => return None,
    };
    Some(Defaults {
        base_url,
        connection: Connection {
            protocol,
            messages_auth,
            ..Connection::default()
        },
        queued: true,
        special_only: true,
        models: &MODELS,
        max_concurrency: 0,
        max_rpm: 0,
        delegate,
    })
}
/// The key a provider is made of DeepSeek's key with.
#[derive(Clone)]
pub enum Key {
    /// One of the user's, kept with the provider.
    Typed(String),
    /// The one DeepSeek Harness holds at the time, kept nowhere.
    Dsh,
}
/// The provider that DeepSeek's `key` makes for `client` beside those of
/// `store`, set as `defaults` has it and named `name`; with `ordinary` it
/// takes the client's ordinary requests too. `None` where the store has one of
/// that key at DeepSeek's own API already. One kept to what it takes over is
/// none that takes ordinary requests.
pub(super) fn addition(
    store: &super::model::Store,
    client: ClientId,
    key: &Key,
    name: &str,
    ordinary: bool,
) -> storage::Result<Option<ProviderCopy>> {
    let copy = ProviderCopy::deepseek(client, name.to_owned(), key, ordinary)?;
    let same = |p: &&super::model::Provider| match key {
        Key::Typed(key) => p.token == *key && official(&p.base_url),
        Key::Dsh => p.key_from == Some(KeySource::Dsh),
    };
    let held = store
        .providers
        .iter()
        .filter(same)
        .any(|p| !(ordinary && p.special_only));
    Ok((!held).then_some(copy))
}
impl super::Gateway {
    /// The key and the name a provider is made of DeepSeek's key with, as
    /// they were asked for: the key as it was typed, or with `follow` DSH's,
    /// and the name or `NAME`.
    pub fn deepseek_entry(
        key: Option<&str>,
        follow: bool,
        name: Option<&str>,
    ) -> storage::Result<(Key, String)> {
        let key = match key {
            Some(_) if follow => {
                return Err(AppError::new(
                    code::TOKEN,
                    "使用 DeepSeek Harness 的 Key 时不能再填写 Key",
                ));
            }
            None if follow => Key::Dsh,
            key => {
                let key = key.unwrap_or_default().trim();
                if key.is_empty() {
                    return Err(AppError::new(code::TOKEN, "请输入 DeepSeek API Key"));
                }
                if key.chars().any(char::is_control) {
                    return Err(AppError::new(code::TOKEN, "Key 不得包含换行"));
                }
                Key::Typed(key.to_owned())
            }
        };
        let name = match name.filter(|name| !name.trim().is_empty()) {
            Some(name) => super::model::name(name)?,
            None => NAME.to_owned(),
        };
        Ok((key, name))
    }
    /// Adds DeepSeek's `key` as a provider of this client's (`addition`).
    /// `false` where the client has one already: it is left as it is.
    pub fn add_deepseek(
        &self,
        key: &Key,
        name: &str,
        ordinary: bool,
        home: &Path,
    ) -> storage::Result<bool> {
        // As a provider added by hand, the first that takes ordinary requests
        // is chosen where none was.
        let copy = addition(
            &self.request_state().store,
            self.0.client,
            key,
            name,
            ordinary,
        )?;
        let Some(copy) = copy else {
            return Ok(false);
        };
        let copies = vec![copy];
        self.edit_checked(Edit::ImportCopies { copies }, &self.revision(), home, None)?;
        Ok(true)
    }
}
/// Whether DeepSeek's own API serves `ability`: what a provider at its host
/// is taken to have while it is set to tell (`super::ability`). The search
/// its models run, Codex's search endpoint, its tools and its files it has;
/// a search of X it answers without running, and of images, embeddings and
/// cached contents it has no endpoint.
pub(super) fn serves(ability: Ability) -> bool {
    match ability {
        Ability::AlphaSearch
        | Ability::HostedSearch
        | Ability::ToolSearch
        | Ability::ToolFetch
        | Ability::ToolOcr
        | Ability::ToolAsr
        | Ability::ToolTts
        | Ability::Files => true,
        Ability::XSearch | Ability::Images | Ability::Embeddings | Ability::CachedContents => false,
    }
}

/// A call of one of DeepSeek's endpoints beside its models.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum App {
    /// `POST /v1/tools/ocr`: a document or image read for its text. The
    /// answer is one JSON object, after newlines that keep the connection
    /// alive while the pages are read.
    Ocr,
    /// `POST /v1/tools/asr`: speech written down, answered in JSON.
    Asr,
    /// `POST /v1/tools/tts`: text spoken, answered with audio as it is made.
    Tts,
    /// `POST /files` asked to parse what it uploads: the file is answered
    /// once its pages are read.
    DocumentParse,
}
impl App {
    pub(super) fn operation(self) -> Operation {
        match self {
            Self::Ocr => Operation::Ocr,
            Self::Asr => Operation::Asr,
            Self::Tts => Operation::Tts,
            Self::DocumentParse => Operation::DocumentParse,
        }
    }
    /// The ability of a provider's that serves it.
    pub(super) fn ability(self) -> Ability {
        match self {
            Self::Ocr => Ability::ToolOcr,
            Self::Asr => Ability::ToolAsr,
            Self::Tts => Ability::ToolTts,
            Self::DocumentParse => Ability::Files,
        }
    }
    /// What its calls are counted under, in usage and in the health a
    /// provider keeps of them apart from that of its models.
    pub(super) fn name(self) -> &'static str {
        self.operation().as_str()
    }
    /// Whether a call may be sent a second time when nothing says whether
    /// the first arrived. Speech either way is only charged once it was
    /// served; a document read or parsed is charged by its pages however
    /// the client's side of it ended, and is not read twice.
    pub(super) fn repeatable(self) -> bool {
        matches!(self, Self::Asr | Self::Tts)
    }
}

/// The endpoint beside the models DSH calls at `path`: `/v1/tools/<tool>`.
fn tool_path(path: &str) -> Option<App> {
    match path.strip_prefix("/v1/tools/")? {
        "ocr" => Some(App::Ocr),
        "asr" => Some(App::Asr),
        "tts" => Some(App::Tts),
        _ => None,
    }
}
/// The endpoint a request of `client` calls: a POST of DSH's to the address
/// of OCR, ASR or TTS. A document parsed on upload is told by its form
/// (`parses`).
pub(super) fn tool(client: ClientId, method: &Method, path: &str) -> Option<App> {
    (client == ClientId::Dsh && *method == Method::POST)
        .then(|| tool_path(path))
        .flatten()
}
/// Whether `path` is the address of OCR, ASR or TTS, whatever is asked of
/// it.
pub(super) fn tool_address(path: &str) -> bool {
    tool_path(path).is_some()
}

/// Where DeepSeek's Files API is: at `/files`, under `/v1` as OpenAI's
/// clients ask for it, and at `/anthropic/v1/files` in Anthropic's shape.
const FILES: [&str; 3] = ["/anthropic/v1/files", "/v1/files", "/files"];
/// The files of DeepSeek's Files API `path` is: `Some(None)` for all of
/// them (a list, an upload), `Some(Some(id))` for the one it names.
pub(super) fn files(path: &str) -> Option<Option<&str>> {
    let rest = FILES.iter().find_map(|prefix| path.strip_prefix(prefix))?;
    if rest.is_empty() {
        return Some(None);
    }
    rest.strip_prefix('/').filter(|id| file_id(id)).map(Some)
}
/// Whether `id` may be the id of a file DeepSeek keeps (`file-api-…`).
pub(super) fn file_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
/// Whether a provider of DSH's answers at `path` beside the paths of its
/// protocol: DSH's web tools, OCR, ASR and TTS, and DeepSeek's files.
pub(super) fn accepts(path: &str) -> bool {
    super::delegation::dsh_tool_path(path).is_some() || tool_address(path) || files(path).is_some()
}
/// Whether `path` is DeepSeek's files outside `/v1`, where only DSH is
/// spoken to.
pub(super) fn beside_versions(path: &str) -> bool {
    !path.starts_with("/v1/") && files(path).is_some()
}
/// The ability a request of DSH's at `path` needs beside what its body
/// asks for: the one of the endpoint it calls, and files for DeepSeek's
/// files.
pub(super) fn ability(path: &str) -> Option<Ability> {
    tool_path(path)
        .map(App::ability)
        .or_else(|| files(path).map(|_| Ability::Files))
}

/// The form field an upload says what its file is for in.
pub(super) const PURPOSE: &str = "purpose";
/// Whether an upload is for its file to be parsed into text as it is
/// uploaded: a document read page by page, and charged so. A file kept as
/// it is (`user_data`, the default of Anthropic's shape) is not.
pub(super) fn parses(purpose: Option<&str>) -> bool {
    matches!(
        purpose.map(str::trim),
        Some("text_recognition" | "rich_layout_recognition")
    )
}

/// The characters DeepSeek charges speech by: a Chinese character counts
/// two, any other one.
pub(super) fn billed_characters(text: &str) -> u64 {
    text.chars().map(|c| if chinese(c) { 2 } else { 1 }).sum()
}
/// Whether `c` is a Chinese character: a CJK unified or compatibility
/// ideograph.
fn chinese(c: char) -> bool {
    matches!(
        u32::from(c),
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F | 0x30000..=0x323AF
    )
}

/// What a request for speech is read for: the characters of its text,
/// counted as the body streams by; the text itself is not kept.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct Speech {
    text: Counted,
}
impl Speech {
    pub(super) const NEEDLES: &'static [&'static str] = &["\"text\""];
    /// The characters the text is charged by, when it was a string.
    pub(super) fn characters(&self) -> Option<u64> {
        self.text.0
    }
}
#[derive(Default)]
struct Counted(Option<u64>);
impl<'de> Deserialize<'de> for Counted {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Counting;
        impl de::Visitor<'_> for Counting {
            type Value = Counted;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a text")
            }
            fn visit_str<E: de::Error>(self, text: &str) -> Result<Counted, E> {
                Ok(Counted(Some(billed_characters(text))))
            }
        }
        deserializer.deserialize_str(Counting)
    }
}

/// What a conversation in Chat Completions may name of DeepSeek's files: a
/// `file` part of a message's content, `{"type": "file", "file_id": …}`.
/// Nothing else of the body is read for one.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct Conversation {
    messages: Vec<Message>,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct Message {
    content: Parts,
}
/// A message's content: its parts, or none where it is text alone.
#[derive(Default)]
struct Parts(Vec<Part>);
impl<'de> Deserialize<'de> for Parts {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Listing;
        impl<'de> de::Visitor<'de> for Listing {
            type Value = Parts;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a message's content")
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Parts, E> {
                Ok(Parts::default())
            }
            fn visit_unit<E: de::Error>(self) -> Result<Parts, E> {
                Ok(Parts::default())
            }
            fn visit_none<E: de::Error>(self) -> Result<Parts, E> {
                Ok(Parts::default())
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Parts, A::Error> {
                let mut parts = Vec::new();
                while let Some(part) = seq.next_element()? {
                    parts.push(part);
                }
                Ok(Parts(parts))
            }
        }
        deserializer.deserialize_any(Listing)
    }
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct Part {
    #[serde(rename = "type")]
    kind: Option<String>,
    file_id: Option<String>,
}
impl Conversation {
    /// The words a body that names a file holds.
    pub(super) const NEEDLES: &'static [&'static str] = &["file_id"];
    /// The ids of the files the conversation names.
    pub(super) fn files(&self) -> impl Iterator<Item = &str> {
        self.messages
            .iter()
            .flat_map(|message| &message.content.0)
            .filter(|part| part.kind.as_deref() == Some("file"))
            .filter_map(|part| part.file_id.as_deref())
            .filter(|id| file_id(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::{
        model::{Delegated, Store},
        test_support::form,
    };
    use serde_json::json;

    const FLASH: &str = "deepseek-flash";
    const PRO: &str = "deepseek-v4-pro";

    #[test]
    fn what_is_of_the_key_is_asked_at_the_host_whatever_the_protocol() {
        for base in [
            "https://api.deepseek.com",
            "https://api.deepseek.com/v1",
            "https://api.deepseek.com/anthropic",
            "https://API.deepseek.com/anthropic/v1/",
        ] {
            assert!(official(base), "{base}");
            for (path, asked) in [
                ("/v1/models", "https://api.deepseek.com/v1/models"),
                ("/user/balance", "https://api.deepseek.com/user/balance"),
            ] {
                assert_eq!(
                    beside_protocols(base, path).unwrap().as_str(),
                    asked,
                    "{base}"
                );
            }
        }
        for base in [
            "https://relay.example.invalid/deepseek/v1",
            "https://api.deepseek.com.example.invalid/v1",
            "http://127.0.0.1:9/v1",
            "",
        ] {
            assert!(!official(base), "{base}");
            assert_eq!(beside_protocols(base, "/v1/models"), None, "{base}");
        }
    }

    /// The store of `client`'s gateway once DeepSeek's key is added to it.
    fn added(client: ClientId) -> Store {
        let mut store = Store::default();
        let key = Key::Typed("sk-test".into());
        let copy = ProviderCopy::deepseek(client, "DeepSeek".into(), &key, false).unwrap();
        let copy = Box::new(copy);
        store.edit(Edit::ImportCopy { copy }, false).unwrap();
        store
    }

    #[test]
    fn a_provider_of_deepseeks_key_is_set_for_each_client_as_its_defaults_are() {
        let none = Some("none");
        // Where it is reached and how, then the model and effort it runs a
        // compaction, an auxiliary request, a search and a fetch on.
        type Taken<'a> = Option<(Option<&'a str>, Option<&'a str>)>;
        let on = |model: &'static str| -> Taken<'static> { Some((Some(model), none)) };
        let cases = [
            (
                ClientId::Codex,
                "https://api.deepseek.com/v1",
                Protocol::Responses,
                None,
                [None, on(FLASH), on(PRO), None],
            ),
            (
                ClientId::Claude,
                "https://api.deepseek.com/anthropic/v1",
                Protocol::Messages,
                Some(MessagesAuth::Bearer),
                [on(FLASH), on(FLASH), on(FLASH), None],
            ),
            (
                ClientId::Grok,
                "https://api.deepseek.com/v1",
                Protocol::Responses,
                None,
                [None, None, on(PRO), None],
            ),
            (
                ClientId::Dsh,
                "https://api.deepseek.com/v1",
                Protocol::ChatCompletions,
                None,
                [None, None, Some((None, None)), Some((None, None))],
            ),
        ];
        for (client, address, protocol, auth, taken) in cases {
            let store = added(client);
            let [provider] = store.providers.as_slice() else {
                panic!("{client:?}");
            };
            assert_eq!(
                (provider.name.as_str(), provider.token.as_str()),
                ("DeepSeek", "sk-test")
            );
            assert!(official(&provider.base_url));
            assert_eq!(provider.base_url, address, "{client:?}");
            // As the form keeps the address it is given.
            let mut typed = Store::default();
            let entered = defaults(client).unwrap().base_url;
            typed
                .edit(form(json!({"baseUrl": entered, "token": "sk-test"})), false)
                .unwrap();
            assert_eq!(typed.providers[0].base_url, address, "{client:?}");
            assert!(provider.queued && provider.special_only, "{client:?}");
            assert!(!provider.quota_off);
            assert_eq!((provider.max_concurrency, provider.max_rpm), (0, 0));
            assert_eq!(
                provider.allowed_models.as_deref(),
                Some([FLASH.to_owned(), PRO.to_owned()].as_slice())
            );
            let connection = &store.grok_connections[&provider.id];
            assert_eq!(
                (connection.protocol, connection.messages_auth),
                (protocol, auth),
                "{client:?}"
            );
            assert!(connection.headers.is_empty() && connection.query.is_empty());
            let delegate = &store.delegates[&provider.id];
            assert_eq!(
                [
                    Delegated::Compaction,
                    Delegated::Auxiliary,
                    Delegated::WebSearch,
                    Delegated::WebFetch
                ]
                .map(|kind| delegate.takes(kind)),
                taken,
                "{client:?}"
            );
            // Codex's review of a command is left to the others.
            assert_eq!(
                delegate.auxiliary_skips_review,
                client == ClientId::Codex,
                "{client:?}"
            );
            // DeepSeek Harness's models are each served as the one named.
            let mapping = store.dsh_models.get(&provider.id);
            assert_eq!(mapping.is_some(), client == ClientId::Dsh, "{client:?}");
            if let Some(mapping) = mapping {
                assert_eq!(mapping, &own_models());
                assert_eq!(
                    (mapping.resolve(FLASH), mapping.resolve(PRO)),
                    (Some(FLASH), Some(PRO))
                );
                assert_eq!(Some(mapping.allowed()), provider.allowed_models);
            }
            // The first provider of a gateway is not chosen for its
            // conversations by being added.
            assert_eq!(store.selected, None);
        }
        for client in [ClientId::Agy, ClientId::Pi] {
            assert!(defaults(client).is_none());
            let key = Key::Typed("sk-test".into());
            assert!(ProviderCopy::deepseek(client, "DeepSeek".into(), &key, false).is_err());
        }
    }

    #[test]
    fn the_key_and_the_name_are_kept_as_typed_or_refused() {
        let typed = super::super::Gateway::deepseek_entry;
        let entry = |key, name| typed(Some(key), false, name);
        let (key, name) = entry(" sk-test\n", None).unwrap();
        assert!(matches!(key, Key::Typed(key) if key == "sk-test"));
        assert_eq!(name, "DeepSeek");
        assert_eq!(entry("sk-test", Some("  ")).unwrap().1, "DeepSeek");
        assert_eq!(entry("sk-test", Some(" Mine ")).unwrap().1, "Mine");
        for key in ["", "  ", "sk-\ntest", "sk-\ttest"] {
            assert_eq!(entry(key, None).err().unwrap().code, code::TOKEN, "{key:?}");
        }
        // It is either typed or DSH's, never both and never neither.
        assert!(matches!(typed(None, true, None).unwrap().0, Key::Dsh));
        for (key, follow) in [(None, false), (Some("sk-test"), true)] {
            assert_eq!(typed(key, follow, None).err().unwrap().code, code::TOKEN);
        }
        let long = "x".repeat(121);
        for name in [long.as_str(), "line\nbreak"] {
            assert_eq!(
                entry("sk-test", Some(name)).err().unwrap().code,
                code::NAME,
                "{name:?}"
            );
        }
    }

    #[test]
    fn a_new_dsh_provider_at_deepseeks_own_api_serves_its_models_by_name() {
        let save = |id: Option<&str>, base: &str| -> Edit {
            serde_json::from_value(json!({
                "op": "saveDshProvider", "id": id, "baseUrl": base, "token": "sk-test",
                "protocol": "chat_completions",
            }))
            .unwrap()
        };
        let mut store = Store::default();
        store
            .edit(save(None, "https://api.deepseek.com"), false)
            .unwrap();
        store
            .edit(save(None, "https://relay.example.invalid/v1"), false)
            .unwrap();
        let (own, relay) = (store.providers[0].clone(), store.providers[1].clone());
        assert_eq!(own.base_url, "https://api.deepseek.com/v1");
        assert_eq!(store.dsh_models[&own.id], own_models());
        assert_eq!(
            own.allowed_models.as_deref(),
            Some([FLASH.to_owned(), PRO.to_owned()].as_slice())
        );
        // A relay's models are whatever it names them: none is guessed.
        assert_eq!(store.dsh_models.get(&relay.id), None);
        assert_eq!(relay.allowed_models, None);
        // What the user mapped since is kept when the provider is saved
        // again, and a provider moved to DeepSeek's is given nothing.
        let mapping = dsh::ModelMapping([(FLASH.to_owned(), None)].into());
        let id = own.id.clone();
        store
            .edit(Edit::DshModelsProvider { id, mapping }, false)
            .unwrap();
        let kept = store.dsh_models[&own.id].clone();
        store
            .edit(save(Some(&own.id), "https://api.deepseek.com/v1"), false)
            .unwrap();
        store
            .edit(save(Some(&relay.id), "https://api.deepseek.com/v1"), false)
            .unwrap();
        assert_eq!(store.dsh_models[&own.id], kept);
        assert_eq!(store.providers[0].allowed_models, Some(vec![]));
        assert_eq!(store.dsh_models.get(&relay.id), None);
        assert_eq!(store.providers[1].allowed_models, None);
    }

    #[test]
    fn deepseek_has_its_search_its_tools_and_its_files() {
        let has = serves;
        assert!(has(Ability::AlphaSearch) && has(Ability::HostedSearch) && has(Ability::Files));
        assert!(has(Ability::ToolSearch) && has(Ability::ToolFetch));
        assert!(has(Ability::ToolOcr) && has(Ability::ToolAsr) && has(Ability::ToolTts));
        assert!(!has(Ability::XSearch) && !has(Ability::Images));
        assert!(!has(Ability::Embeddings) && !has(Ability::CachedContents));
    }

    #[test]
    fn each_endpoint_is_dshs_alone_at_its_own_address() {
        for (path, app) in [
            ("/v1/tools/ocr", App::Ocr),
            ("/v1/tools/asr", App::Asr),
            ("/v1/tools/tts", App::Tts),
        ] {
            assert_eq!(tool(ClientId::Dsh, &Method::POST, path), Some(app));
            assert_eq!(tool(ClientId::Dsh, &Method::GET, path), None);
            assert_eq!(tool(ClientId::Codex, &Method::POST, path), None);
            assert!(accepts(path) && tool_address(path));
            assert_eq!(ability(path), Some(app.ability()));
        }
        for path in ["/v1/tools/ocr/", "/tools/ocr", "/v1/tools/search2"] {
            assert_eq!(tool(ClientId::Dsh, &Method::POST, path), None, "{path}");
        }
        assert!(accepts("/v1/tools/search") && accepts("/v1/tools/fetch"));
        assert!(!accepts("/v1/chat/completions") && !accepts("/v1/models"));
        // Speech is asked for again as a search is; a page read or a
        // document parsed is not.
        assert!(App::Asr.repeatable() && App::Tts.repeatable());
        assert!(!App::Ocr.repeatable() && !App::DocumentParse.repeatable());
        assert_eq!(App::DocumentParse.ability(), Ability::Files);
        assert_eq!(App::Tts.name(), "tts");
    }

    #[test]
    fn files_are_at_each_of_deepseeks_addresses_by_their_ids() {
        for prefix in FILES {
            assert_eq!(files(prefix), Some(None), "{prefix}");
            assert_eq!(
                files(&format!("{prefix}/file-api-fixture_1")),
                Some(Some("file-api-fixture_1"))
            );
            assert_eq!(files(&format!("{prefix}/")), None);
            assert_eq!(files(&format!("{prefix}/a/b")), None);
            assert_eq!(files(&format!("{prefix}/a%2Fb")), None);
            assert_eq!(ability(prefix), Some(Ability::Files));
        }
        assert_eq!(files("/filesystem"), None);
        assert_eq!(files("/v1beta/files"), None);
        assert!(beside_versions("/files") && beside_versions("/anthropic/v1/files/x"));
        assert!(!beside_versions("/v1/files") && !beside_versions("/v1/chat/completions"));
        assert!(!file_id(&"x".repeat(257)) && file_id(&"x".repeat(256)));
    }

    #[test]
    fn a_document_is_parsed_when_its_upload_says_so() {
        assert!(parses(Some("text_recognition")));
        assert!(parses(Some("rich_layout_recognition")));
        assert!(!parses(Some("user_data")) && !parses(None) && !parses(Some("")));
    }

    #[test]
    fn speech_is_charged_by_its_characters_a_chinese_one_twice() {
        assert_eq!(billed_characters("Hi, 1 2"), 7);
        assert_eq!(billed_characters("你好，DeepSeek"), 2 * 2 + 1 + 8);
        assert_eq!(billed_characters("𠀀"), 2);
        assert_eq!(billed_characters("ひらがな한글"), 6);
        let read = |body: &str| {
            serde_json::from_str::<Speech>(body)
                .ok()
                .map(|s| s.characters())
        };
        assert_eq!(
            read(r#"{"voice_id":"stella","text":"你好 world","format":"pcm"}"#),
            Some(Some(10))
        );
        assert_eq!(read(r#"{"text":"你"}"#), Some(Some(2)));
        assert_eq!(read(r#"{"voice_id":"stella"}"#), Some(None));
        assert_eq!(read(r#"{"text":5}"#), None);
    }

    #[test]
    fn a_conversation_names_the_files_of_its_file_parts_alone() {
        let body = serde_json::json!({
            "model": "deepseek-flash",
            "messages": [
                {"role": "system", "content": "file_id file-api-not-a-part"},
                {"role": "user", "content": [
                    {"type": "file", "file_id": "file-api-one"},
                    {"type": "text", "text": "{\"type\":\"file\",\"file_id\":\"file-api-text\"}"},
                    {"type": "image_url", "image_url": {"url": "https://example.invalid/file_id"}},
                    {"type": "file", "file_data": "data:image/png;base64,AA=="},
                    {"type": "file", "file_id": "../escape"}
                ]},
                {"role": "assistant", "content": null},
                {"role": "user", "content": [{"type": "file", "file_id": "file-api-two"}]}
            ]
        });
        let conversation: Conversation = serde_json::from_value(body).unwrap();
        assert_eq!(
            conversation.files().collect::<Vec<_>>(),
            ["file-api-one", "file-api-two"]
        );
        let none: Conversation = serde_json::from_str(r#"{"messages":[]}"#).unwrap();
        assert_eq!(none.files().count(), 0);
    }
}
