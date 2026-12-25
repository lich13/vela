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
use super::{model::Ability, ClientId};
use crate::usage::model::Operation;
use hyper::Method;
use serde::{de, Deserialize, Deserializer};

/// The host of DeepSeek's own API.
pub(super) const HOST: &str = "api.deepseek.com";
/// Whether `base` is an address of DeepSeek's own API, whichever of its
/// protocols the path is of.
pub(super) fn official(base: &str) -> bool {
    url::Url::parse(base).is_ok_and(|u| u.host_str() == Some(HOST))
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
