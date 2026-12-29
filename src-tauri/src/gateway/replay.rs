use super::{
    connector::BoxError,
    spool::{Spool, Unkept},
};
use bytes::{Bytes, BytesMut};
use futures_util::StreamExt;
use http_body_util::{combinators::UnsyncBoxBody, BodyExt, Full, StreamBody};
use hyper::{
    body::{Body, Frame},
    HeaderMap,
};
use std::{io, sync::Arc};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
pub type WireBody = UnsyncBoxBody<Bytes, BoxError>;
pub(super) const MEMORY_LIMIT: usize = 2 * 1024 * 1024;
const MAX_BODY: u64 = 1024 * 1024 * 1024;
pub(super) fn decode_prefix(
    bytes: &[u8],
    encoding: &str,
    limit: usize,
) -> Result<Vec<u8>, BoxError> {
    use std::io::Read;
    let decoded = decoder(Box::new(std::io::Cursor::new(bytes)), encoding)?;
    let mut text = Vec::new();
    if let Err(error) = decoded.take(limit as u64).read_to_end(&mut text) {
        // Inspection may receive only a compressed prefix. Keep successfully
        // decoded bytes when the remainder was deliberately cut off.
        if text.is_empty() || error.kind() != io::ErrorKind::UnexpectedEof {
            return Err(error.into());
        }
    }
    Ok(text)
}
/// The body is sent as it is, under no content encoding.
fn plain(encoding: &str) -> bool {
    let encoding = encoding.trim();
    encoding.is_empty() || encoding.eq_ignore_ascii_case("identity")
}
type Reader<'a> = Box<dyn std::io::Read + Send + 'a>;
/// Reads what `reader` holds out of the content encoding it came in.
fn decoder<'a>(reader: Reader<'a>, encoding: &str) -> Result<Reader<'a>, BoxError> {
    Ok(match encoding.trim().to_ascii_lowercase().as_str() {
        "" | "identity" => reader,
        "gzip" => Box::new(flate2::read::GzDecoder::new(reader)),
        "deflate" => Box::new(flate2::read::ZlibDecoder::new(reader)),
        "zstd" => Box::new(zstd::stream::read::Decoder::new(reader)?),
        "br" => Box::new(brotli::Decompressor::new(reader, 4096)),
        _ => return Err(io::Error::other("unsupported inspection encoding").into()),
    })
}
/// What a blocking reader holds, as the stream a multipart form is read from.
fn chunks(
    reader: impl std::io::Read + Send + 'static,
) -> impl futures_util::Stream<Item = io::Result<Bytes>> + Send + 'static {
    futures_util::stream::try_unfold(reader, |mut reader| async move {
        let mut chunk = vec![0; 64 * 1024];
        let count = reader.read(&mut chunk)?;
        if count == 0 {
            return Ok::<_, io::Error>(None);
        }
        chunk.truncate(count);
        Ok(Some((Bytes::from(chunk), reader)))
    })
}
/// `decode_prefix` of bytes held already: a plain body comes back as it is,
/// uncopied.
fn decode(bytes: Bytes, encoding: &str, limit: usize) -> Result<Bytes, BoxError> {
    if plain(encoding) {
        return Ok(bytes.slice(..bytes.len().min(limit)));
    }
    decode_prefix(&bytes, encoding, limit).map(Bytes::from)
}
/// `held`, an object of the request, with `member` set to `text`: an object
/// of that member alone where there was none, or the null a client sends
/// for none.
fn set_within(held: Option<serde_json::Value>, member: &str, text: String) -> serde_json::Value {
    match held {
        Some(serde_json::Value::Object(mut object)) => {
            object.insert(member.into(), text.into());
            serde_json::Value::Object(object)
        }
        _ => serde_json::json!({ member: text }),
    }
}
/// One change `Replay::rewritten` makes to a request beside its model. Each
/// is to one member of the request itself; every other member is sent as it
/// came.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Patch {
    /// `member` of the request's object `holder` set to `text`, as a
    /// reasoning effort is set in the object that holds it: the rest of that
    /// object is kept.
    Within {
        holder: &'static str,
        member: &'static str,
        text: String,
    },
    /// The request's own `member` set to `text`.
    Top { member: &'static str, text: String },
    /// The request's own `member` made `value`, whatever it held. A request
    /// without that member is given it only where `added`.
    Replace {
        member: &'static str,
        value: serde_json::Value,
        added: bool,
    },
    /// `member` taken out of the request's object `holder`, and the object
    /// with it where it held nothing else.
    Remove {
        holder: &'static str,
        member: &'static str,
    },
}
/// What a patch makes of the member it is to.
enum Patched {
    Set(serde_json::Value),
    Gone,
    Kept,
}
impl Patch {
    /// The member of the request itself the change is to.
    fn member(&self) -> &'static str {
        match self {
            Self::Within { holder, .. } | Self::Remove { holder, .. } => holder,
            Self::Top { member, .. } | Self::Replace { member, .. } => member,
        }
    }
    /// Whether what that member holds decides what becomes of it.
    fn reads(&self) -> bool {
        matches!(self, Self::Within { .. } | Self::Remove { .. })
    }
    /// What becomes of that member: `present` is whether the request has
    /// it, `held` what it holds where the patch `reads` it.
    fn applied(self, present: bool, held: Option<serde_json::Value>) -> Patched {
        match self {
            Self::Within { member, text, .. } => Patched::Set(set_within(held, member, text)),
            Self::Top { text, .. } => Patched::Set(text.into()),
            Self::Replace { value, added, .. } if present || added => Patched::Set(value),
            Self::Replace { .. } => Patched::Kept,
            Self::Remove { member, .. } => {
                let Some(serde_json::Value::Object(mut object)) = held else {
                    return Patched::Kept;
                };
                if object.remove(member).is_none() {
                    Patched::Kept
                } else if object.is_empty() {
                    Patched::Gone
                } else {
                    Patched::Set(serde_json::Value::Object(object))
                }
            }
        }
    }
}
pub fn empty() -> WireBody {
    Full::new(Bytes::new())
        .map_err(|e| match e {})
        .boxed_unsync()
}
pub fn full(bytes: impl Into<Bytes>) -> WireBody {
    Full::new(bytes.into())
        .map_err(|e| match e {})
        .boxed_unsync()
}
enum Payload {
    Memory(Bytes),
    Disk(Arc<tempfile::NamedTempFile>),
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum TurnEvidence {
    First,
    History,
    #[default]
    Unknown,
}
#[derive(Clone, serde::Deserialize, Default)]
pub struct RequestHints {
    pub previous_response_id: Option<String>,
    pub model: Option<String>,
    pub speed: Option<String>,
    /// The reasoning effort the request asks for: a level Codex's catalog
    /// knows, in lower case.
    #[serde(skip)]
    pub effort: Option<String>,
    #[serde(default)]
    pub stream: bool,
    #[serde(skip)]
    pub compaction_trigger: bool,
    #[serde(skip)]
    pub compacted_window: Option<String>,
    #[serde(skip)]
    pub first_turn: bool,
    #[serde(skip)]
    pub turn: TurnEvidence,
    #[serde(skip)]
    pub capacity_replay_safe: bool,
    #[serde(skip)]
    pub auxiliary: bool,
    /// The tools the request declares by kind, and how it asks them to be
    /// used.
    #[serde(skip)]
    pub tools: super::declared::DeclaredTools,
    #[serde(skip)]
    pub routing_evidence: crate::usage::model::RoutingEvidence,
}
/// The reasoning effort a request asks for, where its protocol keeps one:
/// Gemini in `generationConfig.thinkingConfig.thinkingLevel`, Responses in
/// `reasoning.effort`, Chat Completions in `reasoning_effort` and Messages in
/// `output_config.effort`. Only a level Codex's catalog knows is one, whatever
/// its case; a thinking budget is a count of tokens and names none.
fn effort(request: &serde_json::Value) -> Option<String> {
    [
        &request["generationConfig"]["thinkingConfig"]["thinkingLevel"],
        &request["reasoning"]["effort"],
        &request["reasoning_effort"],
        &request["output_config"]["effort"],
    ]
    .into_iter()
    .find_map(|level| {
        let level = level.as_str()?.to_ascii_lowercase();
        super::catalog::CODEX_EFFORTS
            .contains(&level.as_str())
            .then_some(level)
    })
}
impl RequestHints {
    pub fn from_value(value: serde_json::Value, projected: bool) -> Result<Self, BoxError> {
        if !value.is_object() {
            return Err(io::Error::other("invalid request metadata").into());
        }
        let mut hints = Self {
            speed: crate::usage::model::speed(&value["speed"]),
            effort: effort(&value),
            previous_response_id: value
                .get("previous_response_id")
                .filter(|v| !v.is_null())
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| io::Error::other("invalid response cursor"))
                })
                .transpose()?,
            model: value
                .get("model")
                .filter(|v| !v.is_null())
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| io::Error::other("invalid model"))
                })
                .transpose()?,
            stream: value
                .get("stream")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            auxiliary: value.get("generate").and_then(serde_json::Value::as_bool) == Some(false),
            tools: super::declared::DeclaredTools::of(&value),
            ..Default::default()
        };
        if let Some(input) = value.get("input").and_then(serde_json::Value::as_array) {
            hints.compaction_trigger = input.iter().any(|v| {
                v.get("type").and_then(serde_json::Value::as_str) == Some("compaction_trigger")
            });
            hints.compacted_window = input
                .iter()
                .rev()
                .find_map(|v| super::compaction::fingerprint(v, projected));
        }
        hints.auxiliary |= value.get("input").is_some_and(|input| match input {
            serde_json::Value::String(s) => s.is_empty(),
            serde_json::Value::Array(a) => a.is_empty(),
            _ => false,
        });
        hints.first_turn = !hints.auxiliary
            && hints.previous_response_id.is_none()
            && !hints.compaction_trigger
            && hints.compacted_window.is_none()
            && first_turn_input(value.get("input"));
        hints.turn = if hints.first_turn {
            TurnEvidence::First
        } else if hints.previous_response_id.is_some()
            || hints.compacted_window.is_some()
            || value
                .get("input")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|items| {
                    items.iter().any(|item| {
                        item.get("role").and_then(serde_json::Value::as_str) == Some("assistant")
                            || item
                                .get("type")
                                .and_then(serde_json::Value::as_str)
                                .is_some_and(|kind| {
                                    matches!(
                                        kind,
                                        "function_call"
                                            | "function_call_output"
                                            | "reasoning"
                                            | "compaction"
                                            | "context_compaction"
                                            | "tool_result"
                                    )
                                })
                    })
                })
        {
            TurnEvidence::History
        } else {
            TurnEvidence::Unknown
        };
        // A Messages request carries its whole conversation and no `input`:
        // one nobody has answered yet is a first turn.
        if value.get("input").is_none() {
            if let Some(messages) = value.get("messages").and_then(serde_json::Value::as_array) {
                hints.turn = messages_turn(messages);
                hints.first_turn = hints.turn == TurnEvidence::First;
            }
        }
        // History evidence alone can coexist with unknown or provider-local
        // references. Capacity spillover requires every input item to be known.
        hints.capacity_replay_safe = hints.turn == TurnEvidence::History
            && hints.previous_response_id.is_none()
            && !hints.compaction_trigger
            && !hints.auxiliary
            && ["conversation", "conversation_id"]
                .iter()
                .all(|key| value.get(key).is_none_or(serde_json::Value::is_null))
            && value
                .get("input")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|items| {
                    !items.is_empty()
                        && items.iter().all(|item| {
                            let kind = match item.get("type") {
                                None => "message",
                                Some(serde_json::Value::String(kind)) => kind,
                                _ => return false,
                            };
                            match kind {
                                "message" | "input_message" => matches!(
                                    item.get("role").and_then(serde_json::Value::as_str),
                                    Some("user" | "assistant" | "system" | "developer")
                                ),
                                "additional_tools" => {
                                    item.get("role").and_then(serde_json::Value::as_str)
                                        == Some("developer")
                                }
                                "function_call"
                                | "function_call_output"
                                | "reasoning"
                                | "compaction"
                                | "context_compaction"
                                | "tool_result" => true,
                                _ => false,
                            }
                        })
                });
        use crate::usage::model::{RoutingEvidence, RoutingInput};
        hints.routing_evidence = RoutingEvidence {
            input: if hints.auxiliary {
                RoutingInput::Warmup
            } else if hints.previous_response_id.is_some() {
                RoutingInput::ResponseCursor
            } else if hints.compaction_trigger || hints.compacted_window.is_some() {
                RoutingInput::Compaction
            } else {
                match hints.turn {
                    TurnEvidence::First => RoutingInput::FirstTurn,
                    TurnEvidence::History => RoutingInput::History,
                    TurnEvidence::Unknown if value.get("input").is_none() => {
                        RoutingInput::MissingInput
                    }
                    TurnEvidence::Unknown => RoutingInput::UnknownStructure,
                }
            },
            has_tool_declarations: value
                .get("input")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|items| {
                    items.iter().any(|item| {
                        item.get("type").and_then(serde_json::Value::as_str)
                            == Some("additional_tools")
                            && item.get("role").and_then(serde_json::Value::as_str)
                                == Some("developer")
                    })
                }),
            restriction: None,
            ..Default::default()
        };
        Ok(hints)
    }
}
/// What the roles of a Messages or Chat conversation tell: only the user and
/// the system, or the developer in its place, have spoken in a first turn,
/// and an assistant's message is history. Anything else proves neither.
fn message_role(message: &serde_json::Value) -> &str {
    message
        .get("role")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("unknown")
}
fn messages_turn(messages: &[serde_json::Value]) -> TurnEvidence {
    if messages.iter().any(|m| message_role(m) == "assistant") {
        TurnEvidence::History
    } else if messages.iter().any(|m| message_role(m) == "user")
        && messages
            .iter()
            .all(|m| matches!(message_role(m), "user" | "system" | "developer"))
    {
        TurnEvidence::First
    } else {
        TurnEvidence::Unknown
    }
}
// Structural evidence only. Unknown/truncated arrays never prove a new conversation.
fn first_turn_input(input: Option<&serde_json::Value>) -> bool {
    use serde_json::Value;
    match input {
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(items)) if !items.is_empty() => {
            let mut users = 0;
            for item in items {
                let kind = match item.get("type") {
                    None => "message",
                    Some(Value::String(kind)) => kind,
                    _ => return false,
                };
                // The current Codex client sends tool declarations inside input.
                // They are initialization metadata, and cannot supply user/history evidence.
                if kind == "additional_tools" {
                    if item.get("role").and_then(Value::as_str) != Some("developer") {
                        return false;
                    }
                    continue;
                }
                if !matches!(kind, "message" | "input_message") {
                    return false;
                }
                match item.get("role").and_then(Value::as_str) {
                    Some("user") => users += 1,
                    Some("system" | "developer") => (),
                    _ => return false,
                }
            }
            users > 0
        }
        _ => false,
    }
}
/// A request as `Replay::rewritten` made it, and what it was made of.
struct Rewritten {
    model: Option<String>,
    patches: Vec<Patch>,
    vertex: Option<(String, String)>,
    body: Bytes,
    address: Option<String>,
}
pub struct Replay {
    payload: Payload,
    trailers: Option<HeaderMap>,
    pub length: u64,
    /// The last one made, where it is small enough for memory: a provider
    /// asked again is sent the same.
    rewritten: parking_lot::Mutex<Option<Rewritten>>,
}
impl Replay {
    pub async fn capture_progress<B>(
        mut body: B,
        spool: &Spool,
        idle: Option<std::time::Duration>,
    ) -> Result<Self, BoxError>
    where
        B: Body<Data = Bytes> + Unpin,
        B::Error: std::error::Error + Send + Sync + 'static,
    {
        Self::capture_observed(&mut body, spool, idle, |_| {}).await
    }
    pub async fn capture_observed<B>(
        mut body: B,
        spool: &Spool,
        idle: Option<std::time::Duration>,
        mut observed: impl FnMut(&[u8]),
    ) -> Result<Self, BoxError>
    where
        B: Body<Data = Bytes> + Unpin,
        B::Error: std::error::Error + Send + Sync + 'static,
    {
        Self::capture_until(&mut body, spool, idle, |bytes| {
            observed(bytes);
            false
        })
        .await
    }
    /// Bounded memory staging until an inspected protocol boundary. The caller
    /// retains the unread upstream body; temporary files are removed on drop.
    /// An error of this machine's own storage is an `Unkept`.
    pub async fn capture_until<B>(
        body: &mut B,
        spool: &Spool,
        idle: Option<std::time::Duration>,
        mut observed: impl FnMut(&[u8]) -> bool,
    ) -> Result<Self, BoxError>
    where
        B: Body<Data = Bytes> + Unpin,
        B::Error: std::error::Error + Send + Sync + 'static,
    {
        let mut memory =
            BytesMut::with_capacity(body.size_hint().lower().min(MEMORY_LIMIT as u64) as usize);
        let mut disk = None;
        let mut writer = None;
        let mut length = 0;
        let mut trailers = None;
        loop {
            let frame = if let Some(idle) = idle {
                tokio::time::timeout(idle, body.frame())
                    .await
                    .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "upstream body idle"))?
            } else {
                body.frame().await
            };
            let Some(frame) = frame else {
                break;
            };
            let frame = frame?;
            match frame.into_data() {
                Ok(chunk) => {
                    let stop = observed(&chunk);
                    length += chunk.len() as u64;
                    if length > MAX_BODY {
                        return Err(io::Error::other("请求超过 1 GiB").into());
                    }
                    if writer.is_none() && memory.len() + chunk.len() > MEMORY_LIMIT {
                        let (kept, mut file) = spool.file().await?;
                        file.write_all(&memory).await.map_err(Unkept)?;
                        memory = BytesMut::new();
                        writer = Some(file);
                        disk = Some(Arc::new(kept));
                    }
                    if let Some(f) = writer.as_mut() {
                        f.write_all(&chunk).await.map_err(Unkept)?;
                    } else {
                        memory.extend_from_slice(&chunk);
                    }
                    if stop {
                        break;
                    }
                }
                Err(frame) => {
                    if let Ok(t) = frame.into_trailers() {
                        trailers = Some(t);
                    }
                }
            }
        }
        if let Some(f) = writer.as_mut() {
            f.flush().await.map_err(Unkept)?;
        }
        Ok(Self {
            payload: disk
                .map(Payload::Disk)
                .unwrap_or_else(|| Payload::Memory(memory.freeze())),
            trailers,
            length,
            rewritten: Default::default(),
        })
    }
    /// The bytes as they arrived, read from the start.
    fn reader(&self) -> io::Result<Reader<'static>> {
        Ok(match &self.payload {
            Payload::Memory(bytes) => Box::new(std::io::Cursor::new(bytes.clone())),
            Payload::Disk(file) => Box::new(file.reopen()?),
        })
    }
    pub fn body(&self) -> WireBody {
        if self.trailers.is_none() {
            if let Payload::Memory(bytes) = &self.payload {
                return full(bytes.clone());
            }
        }
        let trailers = self.trailers.clone();
        let body = match &self.payload {
            Payload::Memory(bytes) => {
                let mut items: Vec<Result<Frame<Bytes>, BoxError>> = Vec::with_capacity(2);
                if !bytes.is_empty() {
                    items.push(Ok(Frame::data(bytes.clone())));
                }
                if let Some(t) = trailers {
                    items.push(Ok(Frame::trailers(t)));
                }
                StreamBody::new(futures_util::stream::iter(items)).boxed_unsync()
            }
            Payload::Disk(file) => {
                enum DiskState {
                    Init(Arc<tempfile::NamedTempFile>, Option<HeaderMap>),
                    Reading(
                        Arc<tempfile::NamedTempFile>,
                        tokio_util::io::ReaderStream<tokio::fs::File>,
                        Option<HeaderMap>,
                    ),
                    Done,
                }
                let stream = futures_util::stream::unfold(
                    DiskState::Init(file.clone(), trailers),
                    |state| async move {
                        match state {
                            DiskState::Init(file, trailers) => {
                                let reader = match tokio::fs::File::open(file.path()).await {
                                    Ok(r) => r,
                                    Err(e) => {
                                        return Some((Err(BoxError::from(e)), DiskState::Done))
                                    }
                                };
                                let mut stream =
                                    tokio_util::io::ReaderStream::with_capacity(reader, 64 * 1024);
                                match stream.next().await {
                                    Some(Ok(bytes)) => Some((
                                        Ok(Frame::data(bytes)),
                                        DiskState::Reading(file, stream, trailers),
                                    )),
                                    Some(Err(e)) => Some((Err(BoxError::from(e)), DiskState::Done)),
                                    None => {
                                        trailers.map(|t| (Ok(Frame::trailers(t)), DiskState::Done))
                                    }
                                }
                            }
                            DiskState::Reading(file, mut stream, trailers) => {
                                match stream.next().await {
                                    Some(Ok(bytes)) => Some((
                                        Ok(Frame::data(bytes)),
                                        DiskState::Reading(file, stream, trailers),
                                    )),
                                    Some(Err(e)) => Some((Err(BoxError::from(e)), DiskState::Done)),
                                    None => {
                                        trailers.map(|t| (Ok(Frame::trailers(t)), DiskState::Done))
                                    }
                                }
                            }
                            DiskState::Done => None,
                        }
                    },
                );
                StreamBody::new(stream).boxed_unsync()
            }
        };
        body
    }
    fn validate_hints(hints: RequestHints) -> Result<RequestHints, BoxError> {
        if hints
            .model
            .as_ref()
            .is_some_and(|m| m.is_empty() || m.len() > 256 || m.chars().any(char::is_control))
        {
            return Err(io::Error::other("invalid model").into());
        }
        if hints
            .previous_response_id
            .as_ref()
            .is_some_and(|id| id.len() > 1024)
        {
            return Err(io::Error::other("invalid response cursor").into());
        }
        Ok(hints)
    }
    pub async fn inspect(
        &self,
        encoding: &str,
        content_type: &str,
    ) -> Result<RequestHints, BoxError> {
        let is_multipart = content_type
            .parse::<mime::Mime>()
            .ok()
            .is_some_and(|m| m.type_() == mime::MULTIPART && m.subtype() == mime::FORM_DATA);
        if plain(encoding) && !is_multipart {
            if let Payload::Memory(bytes) = &self.payload {
                if bytes.len() <= 128 * 1024 {
                    let mut projection = super::metadata::Projector::default();
                    projection.feed(bytes);
                    let hints = RequestHints::from_value(
                        projection
                            .finish()
                            .ok_or_else(|| io::Error::other("invalid request metadata"))?,
                        true,
                    )?;
                    return Self::validate_hints(hints);
                }
            }
        }
        let reader = self.reader()?;
        let encoding = encoding.to_owned();
        let content_type = content_type.to_owned();
        tokio::task::spawn_blocking(move || {
            use std::io::Read;
            // serde ignores unknown fields while streaming, including large input arrays.
            let decoded = decoder(reader, &encoding)?.take(MAX_BODY + 1);
            let mime = content_type.parse::<mime::Mime>().ok();
            let hints: RequestHints = if mime
                .as_ref()
                .is_some_and(|m| m.type_() == mime::MULTIPART && m.subtype() == mime::FORM_DATA)
            {
                let boundary = mime
                    .as_ref()
                    .and_then(|m| m.get_param(mime::BOUNDARY))
                    .ok_or_else(|| io::Error::other("missing boundary"))?
                    .as_str();
                if boundary.len() > 200 {
                    return Err(io::Error::other("invalid boundary").into());
                }
                tokio::runtime::Handle::current().block_on(async move {
                    let mut parts = multer::Multipart::new(chunks(decoded), boundary);
                    let mut hints = RequestHints::default();
                    while let Some(mut part) = parts.next_field().await? {
                        let name = part.name().unwrap_or("").to_owned();
                        if ["model", "previous_response_id", "stream"].contains(&name.as_str()) {
                            let mut bytes = Vec::new();
                            while let Some(chunk) = part.chunk().await? {
                                if bytes.len() + chunk.len() > 1024 {
                                    return Err::<_, BoxError>(
                                        io::Error::other("oversized field").into(),
                                    );
                                }
                                bytes.extend_from_slice(&chunk);
                            }
                            let value = String::from_utf8(bytes)?;
                            match name.as_str() {
                                "model" if hints.model.is_none() => hints.model = Some(value),
                                "previous_response_id" if hints.previous_response_id.is_none() => {
                                    hints.previous_response_id = Some(value)
                                }
                                "stream" => hints.stream = value == "true",
                                _ => return Err(io::Error::other("ambiguous field").into()),
                            }
                        }
                    }
                    Ok(hints)
                })?
            } else {
                let mut decoded = decoded;
                let mut projection = super::metadata::Projector::default();
                let mut buffer = [0; 64 * 1024];
                loop {
                    let count = decoded.read(&mut buffer)?;
                    if count == 0 {
                        break;
                    }
                    projection.feed(&buffer[..count]);
                }
                RequestHints::from_value(
                    projection
                        .finish()
                        .ok_or_else(|| io::Error::other("invalid request metadata"))?,
                    true,
                )?
            };
            Self::validate_hints(hints)
        })
        .await
        .map_err(|_| io::Error::other("request inspection interrupted"))?
    }
    /// The request sent as another model, with other settings, or both:
    /// each of `patches` is made in its turn. For Claude on Vertex AI,
    /// `vertex` is the provider's address and the request's path: the body
    /// is made Vertex AI's, and where it goes comes back with it.
    pub async fn rewritten(
        &self,
        encoding: &str,
        model: Option<&str>,
        patches: &[Patch],
        vertex: Option<(&str, &str)>,
    ) -> Result<(Bytes, Option<String>), BoxError> {
        if let Some(last) = &*self.rewritten.lock() {
            let last_vertex = last.vertex.as_ref().map(|(b, p)| (b.as_str(), p.as_str()));
            if last.model.as_deref() == model && last.patches == patches && last_vertex == vertex {
                return Ok((last.body.clone(), last.address.clone()));
            }
        }
        let (body, address) = self.rewrite(encoding, model, patches, vertex).await?;
        *self.rewritten.lock() = (body.len() <= MEMORY_LIMIT).then(|| Rewritten {
            model: model.map(str::to_owned),
            patches: patches.to_vec(),
            vertex: vertex.map(|(base, path)| (base.to_owned(), path.to_owned())),
            body: body.clone(),
            address: address.clone(),
        });
        Ok((body, address))
    }
    async fn rewrite(
        &self,
        encoding: &str,
        model: Option<&str>,
        patches: &[Patch],
        vertex: Option<(&str, &str)>,
    ) -> Result<(Bytes, Option<String>), BoxError> {
        let bytes = self.prefix(MAX_BODY as usize).await?;
        let encoding = encoding.to_owned();
        let model = model.map(str::to_owned);
        let patches = patches.to_vec();
        let vertex = vertex.map(|(base, path)| (base.to_owned(), path.to_owned()));
        tokio::task::spawn_blocking(move || {
            let decoded = decode(bytes, &encoding, MAX_BODY as usize + 1)?;
            if decoded.len() as u64 > MAX_BODY {
                return Err(io::Error::other("request too large").into());
            }
            if let Some((base, path)) = vertex {
                let mut value: serde_json::Value = serde_json::from_slice(&decoded)?;
                let object = value
                    .as_object_mut()
                    .ok_or_else(|| io::Error::other("invalid request"))?;
                if let Some(model) = model {
                    object.insert("model".into(), model.into());
                }
                for patch in patches {
                    let member = patch.member();
                    let held = object.get(member).filter(|_| patch.reads()).cloned();
                    match patch.applied(object.contains_key(member), held) {
                        Patched::Set(value) => {
                            object.insert(member.into(), value);
                        }
                        Patched::Gone => {
                            object.remove(member);
                        }
                        Patched::Kept => {}
                    }
                }
                let address = super::vertex::request(&base, &path, object)
                    .ok_or_else(|| io::Error::other("no vertex address"))?;
                return Ok((Bytes::from(serde_json::to_vec(&value)?), Some(address)));
            }
            let raw_map: std::collections::BTreeMap<String, &serde_json::value::RawValue> =
                serde_json::from_slice(&decoded)
                    .map_err(|_| io::Error::other("invalid request"))?;
            let mut map: std::collections::BTreeMap<
                String,
                std::borrow::Cow<'_, serde_json::value::RawValue>,
            > = raw_map
                .into_iter()
                .map(|(k, v)| (k, std::borrow::Cow::Borrowed(v)))
                .collect();
            if let Some(model) = model {
                map.insert(
                    "model".into(),
                    std::borrow::Cow::Owned(serde_json::value::to_raw_value(&model)?),
                );
            }
            for patch in patches {
                let member = patch.member();
                let raw = map.get(member);
                let held = raw
                    .filter(|_| patch.reads())
                    .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw.get()).ok());
                match patch.applied(raw.is_some(), held) {
                    Patched::Set(value) => {
                        map.insert(
                            member.into(),
                            std::borrow::Cow::Owned(serde_json::value::to_raw_value(&value)?),
                        );
                    }
                    Patched::Gone => {
                        map.remove(member);
                    }
                    Patched::Kept => {}
                }
            }
            Ok((Bytes::from(serde_json::to_vec(&map)?), None))
        })
        .await
        .map_err(|_| io::Error::other("request rewriting interrupted"))?
    }
    /// The body read as `T` as it streams, when it holds one of `needles`:
    /// what `T` leaves out is passed over unkept, however long. `None` where
    /// it holds none of them, or is no `T`.
    pub async fn read<T>(&self, encoding: &str, needles: &'static [&'static str]) -> Option<T>
    where
        T: serde::de::DeserializeOwned + Send + 'static,
    {
        if plain(encoding) {
            if let Payload::Memory(bytes) = &self.payload {
                if !needles
                    .iter()
                    .any(|needle| memchr::memmem::find(bytes, needle.as_bytes()).is_some())
                {
                    return None;
                }
            }
        }
        let reader = self.reader().ok()?;
        let encoding = encoding.to_owned();
        tokio::task::spawn_blocking(move || {
            use std::io::Read;
            let decoded = decoder(reader, &encoding).ok()?;
            serde_json::from_reader(std::io::BufReader::new(decoded.take(MAX_BODY + 1))).ok()
        })
        .await
        .ok()
        .flatten()
    }
    /// The text of the first field named `name` of a multipart form, of at
    /// most 256 bytes: `None` where the body is no form, has no such field
    /// or a longer one. The other fields, files too, are passed over unkept.
    pub async fn form_field(
        &self,
        encoding: &str,
        content_type: &str,
        name: &'static str,
    ) -> Option<String> {
        const LIMIT: usize = 256;
        let boundary = content_type
            .parse::<mime::Mime>()
            .ok()
            .filter(|m| m.type_() == mime::MULTIPART && m.subtype() == mime::FORM_DATA)?
            .get_param(mime::BOUNDARY)
            .map(|b| b.as_str().to_owned())
            .filter(|b| b.len() <= 200)?;
        let reader = self.reader().ok()?;
        let encoding = encoding.to_owned();
        tokio::task::spawn_blocking(move || {
            use std::io::Read;
            let decoded = decoder(reader, &encoding).ok()?.take(MAX_BODY + 1);
            tokio::runtime::Handle::current().block_on(async move {
                let mut parts = multer::Multipart::new(chunks(decoded), boundary);
                while let Some(mut part) = parts.next_field().await.ok()? {
                    if part.name() != Some(name) {
                        continue;
                    }
                    let mut bytes = Vec::new();
                    while let Some(chunk) = part.chunk().await.ok()? {
                        if bytes.len() + chunk.len() > LIMIT {
                            return None;
                        }
                        bytes.extend_from_slice(&chunk);
                    }
                    return String::from_utf8(bytes).ok();
                }
                None
            })
        })
        .await
        .ok()
        .flatten()
    }
    /// The request without one top-level member, or `None` to send it as it
    /// came: when it has no such member, or is not a JSON object at all.
    pub async fn without(&self, encoding: &str, member: &'static str) -> Option<Bytes> {
        let needle = format!("\"{member}\"");
        if let (true, Payload::Memory(bytes)) = (plain(encoding), &self.payload) {
            // Most requests hold no such member, which is seen right here.
            memchr::memmem::find(bytes, needle.as_bytes())?;
        }
        let bytes = self.prefix(MAX_BODY as usize).await.ok()?;
        let encoding = encoding.to_owned();
        tokio::task::spawn_blocking(move || {
            let decoded = decode(bytes, &encoding, MAX_BODY as usize + 1).ok()?;
            if decoded.len() as u64 > MAX_BODY
                || memchr::memmem::find(&decoded, needle.as_bytes()).is_none()
            {
                return None;
            }
            let mut map: std::collections::BTreeMap<String, &serde_json::value::RawValue> =
                serde_json::from_slice(&decoded).ok()?;
            map.remove(member)?;
            serde_json::to_vec(&map).ok().map(Bytes::from)
        })
        .await
        .ok()
        .flatten()
    }
    pub fn has_trailers(&self) -> bool {
        self.trailers.is_some()
    }
    pub async fn prefix(&self, limit: usize) -> Result<Bytes, BoxError> {
        match &self.payload {
            Payload::Memory(bytes) => Ok(bytes.slice(..bytes.len().min(limit))),
            Payload::Disk(file) => {
                let reader = tokio::fs::File::open(file.path()).await?;
                let mut bytes = Vec::new();
                reader.take(limit as u64).read_to_end(&mut bytes).await?;
                Ok(bytes.into())
            }
        }
    }
}

#[cfg(test)]
mod capacity_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn a_messages_conversation_is_told_from_its_first_turn_by_who_has_spoken() {
        let block = json!([{"type":"text","text":"fixture"},{"type":"tool_result","content":"x"}]);
        let said = |role: &str| json!({"role": role, "content": block});
        let many: Vec<_> = (0..300)
            .map(|turn| said(if turn % 2 == 0 { "user" } else { "assistant" }))
            .collect();
        for (messages, turn) in [
            (json!([said("user"), said("system")]), TurnEvidence::First),
            (json!(vec![said("user"); 200]), TurnEvidence::First),
            (
                json!([said("user"), said("assistant"), said("user")]),
                TurnEvidence::History,
            ),
            (json!(many), TurnEvidence::History),
            (json!([said("system")]), TurnEvidence::Unknown),
            (json!([said("user"), said("tool")]), TurnEvidence::Unknown),
            (
                json!([said("user"), {"content": "fixture"}]),
                TurnEvidence::Unknown,
            ),
            (json!([]), TurnEvidence::Unknown),
        ] {
            let value = json!({"model": "claude-fixture", "messages": messages, "stream": true});
            for projected in [false, true] {
                let value = if projected {
                    let mut projector = super::super::metadata::Projector::default();
                    projector.feed(value.to_string().as_bytes());
                    let kept = projector.finish().unwrap();
                    // However long the conversation, a role is kept once.
                    let roles = kept["messages"].as_array().unwrap();
                    assert!(roles.len() <= 3);
                    // Nothing a message said is kept, only who said it.
                    assert!(
                        roles.iter().all(|message| {
                            let message = message.as_object().unwrap();
                            message.len() == 1 && message["role"].is_string()
                        }),
                        "{kept}"
                    );
                    kept
                } else {
                    value.clone()
                };
                let hints = RequestHints::from_value(value, projected).unwrap();
                assert_eq!(hints.turn, turn, "{projected}");
                assert_eq!(hints.first_turn, turn == TurnEvidence::First);
                assert!(!hints.capacity_replay_safe && !hints.auxiliary);
                assert_eq!(hints.model.as_deref(), Some("claude-fixture"));
            }
        }
        // A request with an `input` is told by that, whatever else it carries.
        let both = json!({"input": [{"role": "user", "content": "x"}, {"role": "assistant", "content": "x"}],
            "messages": [{"role": "user", "content": "x"}]});
        let hints = RequestHints::from_value(both, false).unwrap();
        assert!(hints.turn == TurnEvidence::History && !hints.first_turn);
    }

    #[test]
    fn cross_provider_capacity_requires_known_history_and_no_server_local_references() {
        let base = json!({"input":[{"role":"assistant","content":"fixture"},{"role":"user","content":"fixture"}]});
        for projected in [false, true] {
            for (value, safe) in [
                (base.clone(), true),
                (
                    json!({"input":[{"role":"assistant","content":"fixture"},{"type":"item_reference","id":"fixture"}]}),
                    false,
                ),
                (
                    json!({"input":[{"role":"assistant","content":"fixture"},{"type":12,"role":"user"}]}),
                    false,
                ),
                (
                    json!({"input":[{"role":"assistant","content":"fixture"},{"type":"future"}]}),
                    false,
                ),
                (
                    json!({"input":base["input"],"conversation":"fixture"}),
                    false,
                ),
                (
                    json!({"input":base["input"],"previous_response_id":"fixture"}),
                    false,
                ),
                (json!({"input":"fixture"}), false),
            ] {
                let value = if projected {
                    let mut projector = super::super::metadata::Projector::default();
                    projector.feed(value.to_string().as_bytes());
                    projector.finish().unwrap()
                } else {
                    value
                };
                assert_eq!(
                    RequestHints::from_value(value, projected)
                        .unwrap()
                        .capacity_replay_safe,
                    safe
                );
            }
        }
    }

    fn project(value: &serde_json::Value) -> serde_json::Value {
        let mut projector = super::super::metadata::Projector::default();
        projector.feed(value.to_string().as_bytes());
        projector.finish().unwrap()
    }

    #[test]
    fn the_effort_is_read_where_each_protocol_keeps_it() {
        for (request, effort) in [
            // Antigravity CLI, Codex Responses, Chat Completions, Claude Messages.
            (
                json!({"generationConfig":{"thinkingConfig":{"thinkingLevel":"HIGH","includeThoughts":true},"maxOutputTokens":1}}),
                Some("high"),
            ),
            (json!({"reasoning":{"effort":"high"}}), Some("high")),
            (json!({"reasoning_effort":"high"}), Some("high")),
            (json!({"output_config":{"effort":"xhigh"}}), Some("xhigh")),
            // In whatever case it is written.
            (
                json!({"reasoning":{"effort":"XHigh","summary":"auto"}}),
                Some("xhigh"),
            ),
            (
                json!({"generationConfig":{"thinkingConfig":{"thinkingLevel":"MEDIUM"}}}),
                Some("medium"),
            ),
            // A level nobody lists is none, and neither is a budget of tokens.
            (json!({"reasoning":{"effort":"turbo"}}), None),
            (json!({"reasoning_effort":3}), None),
            (
                json!({"generationConfig":{"thinkingConfig":{"thinkingBudget":8192,"includeThoughts":true}}}),
                None,
            ),
            (
                json!({"thinking":{"type":"enabled","budget_tokens":4096}}),
                None,
            ),
            (json!({"model":"fixture-model","reasoning":null}), None),
        ] {
            for projected in [false, true] {
                let value = if projected {
                    project(&request)
                } else {
                    request.clone()
                };
                assert_eq!(
                    RequestHints::from_value(value, projected)
                        .unwrap()
                        .effort
                        .as_deref(),
                    effort,
                    "{request} {projected}"
                );
            }
        }
        // Of the reasoning settings the projection keeps the effort alone.
        assert_eq!(
            project(&json!({"reasoning":{"effort":"high","summary":"auto"}})),
            json!({"reasoning":{"effort":"high"}})
        );
    }

    #[tokio::test]
    async fn the_effort_is_read_however_the_request_is_inspected() {
        let dir = tempfile::tempdir().unwrap();
        let spool = Spool::new(dir.path().into());
        let small = br#"{"model":"fixture-model","reasoning":{"effort":"high"},"input":"fixture"}"#;
        // A body too large to inspect in place is read as a stream.
        let large = json!({"model":"fixture-model","input":"x".repeat(256 * 1024),"output_config":{"effort":"max"}})
            .to_string()
            .into_bytes();
        for (body, encoding, effort) in [
            (small.to_vec(), "identity", "high"),
            (
                crate::gateway::test_support::encoded("gzip", small),
                "gzip",
                "high",
            ),
            (large, "identity", "max"),
        ] {
            let replay = Replay::capture_progress(Full::new(Bytes::from(body)), &spool, None)
                .await
                .unwrap();
            let hints = replay.inspect(encoding, "application/json").await.unwrap();
            assert_eq!(hints.effort.as_deref(), Some(effort), "{encoding}");
        }
    }

    #[tokio::test]
    async fn declared_tools_are_read_however_the_request_is_inspected() {
        use crate::gateway::declared::{HostedTool, ToolChoice};
        let dir = tempfile::tempdir().unwrap();
        let spool = Spool::new(dir.path().into());
        let request = |input: String| {
            json!({
                "model": "fixture-model",
                "input": input,
                "tools": [{"type": "web_search"}, {"type": "x_search"}, {"type": "function", "name": "lookup"}],
                "tool_choice": {"type": "x_search"}
            })
            .to_string()
            .into_bytes()
        };
        let small = request("fixture".into());
        for (body, encoding) in [
            (small.clone(), "identity"),
            (
                crate::gateway::test_support::encoded("gzip", &small),
                "gzip",
            ),
            (request("x".repeat(256 * 1024)), "identity"),
        ] {
            let replay = Replay::capture_progress(Full::new(Bytes::from(body)), &spool, None)
                .await
                .unwrap();
            let hints = replay.inspect(encoding, "application/json").await.unwrap();
            assert!(hints.tools.has(HostedTool::WebSearch), "{encoding}");
            assert!(hints.tools.has(HostedTool::XSearch), "{encoding}");
            assert!(hints.tools.other, "{encoding}");
            assert_eq!(hints.tools.choice, ToolChoice::Named("x_search".into()));
            assert!(hints.tools.forces(HostedTool::XSearch));
        }
    }
}

#[cfg(test)]
mod patch_tests {
    use super::*;
    use serde_json::{json, Value};

    const VERTEX: &str =
        "https://example.invalid/v1/projects/fixture/locations/global/publishers/anthropic";

    /// `body` as it is sent on once `patches` are made, as the request came
    /// and as Vertex AI's, less what Vertex AI's address takes of it.
    async fn patched(body: &Value, patches: &[Patch]) -> [Value; 2] {
        let dir = tempfile::tempdir().unwrap();
        let spool = Spool::new(dir.path().into());
        let replay =
            Replay::capture_progress(Full::new(Bytes::from(body.to_string())), &spool, None)
                .await
                .unwrap();
        let (plain, address) = replay
            .rewritten("identity", None, patches, None)
            .await
            .unwrap();
        assert_eq!(address, None);
        let (vertex, address) = replay
            .rewritten("identity", None, patches, Some((VERTEX, "/v1/messages")))
            .await
            .unwrap();
        assert_eq!(
            address.unwrap(),
            format!("{VERTEX}/models/claude-fixture:rawPredict")
        );
        let mut vertex: Value = serde_json::from_slice(&vertex).unwrap();
        assert!(vertex.as_object_mut().unwrap().remove("model").is_none());
        vertex.as_object_mut().unwrap().remove("anthropic_version");
        let mut plain: Value = serde_json::from_slice(&plain).unwrap();
        assert_eq!(
            plain.as_object_mut().unwrap().remove("model"),
            Some(json!("claude-fixture"))
        );
        [plain, vertex]
    }
    /// A request that holds `members`, and what else every request does.
    fn request(members: Value) -> Value {
        let mut body = json!({"model": "claude-fixture", "max_tokens": 32,
            "unknown": 9007199254740993u64,
            "messages": [{"role": "user", "content": "fixture"}]});
        body.as_object_mut()
            .unwrap()
            .extend(members.as_object().unwrap().clone());
        body
    }

    #[tokio::test]
    async fn each_patch_changes_its_own_member_and_nothing_beside_it() {
        let within = Patch::Within {
            holder: "holder",
            member: "kept",
            text: "set".into(),
        };
        let top = Patch::Top {
            member: "holder",
            text: "set".into(),
        };
        let replace = |added| Patch::Replace {
            member: "holder",
            value: json!({"type": "disabled"}),
            added,
        };
        let remove = Patch::Remove {
            holder: "holder",
            member: "kept",
        };
        let none = json!({});
        for (held, patch, left) in [
            // A member of an object is set, and the rest of it kept.
            (
                json!({"holder": {"kept": "old", "beside": 1}}),
                within.clone(),
                json!({"holder": {"kept": "set", "beside": 1}}),
            ),
            (
                json!({"holder": null}),
                within.clone(),
                json!({"holder": {"kept": "set"}}),
            ),
            (none.clone(), within, json!({"holder": {"kept": "set"}})),
            // A member of the request itself.
            (
                json!({"holder": {"kept": "old"}}),
                top.clone(),
                json!({"holder": "set"}),
            ),
            (none.clone(), top, json!({"holder": "set"})),
            // A member made another whole, and given only where asked.
            (
                json!({"holder": {"type": "enabled", "budget_tokens": 1024}}),
                replace(false),
                json!({"holder": {"type": "disabled"}}),
            ),
            (none.clone(), replace(false), none.clone()),
            (
                json!({"holder": "adaptive"}),
                replace(true),
                json!({"holder": {"type": "disabled"}}),
            ),
            (
                none.clone(),
                replace(true),
                json!({"holder": {"type": "disabled"}}),
            ),
            // A member taken out, and its object with it once that is empty.
            (
                json!({"holder": {"kept": "old", "beside": 1}}),
                remove.clone(),
                json!({"holder": {"beside": 1}}),
            ),
            (
                json!({"holder": {"kept": "old"}}),
                remove.clone(),
                none.clone(),
            ),
            (
                json!({"holder": {"beside": 1}}),
                remove.clone(),
                json!({"holder": {"beside": 1}}),
            ),
            (
                json!({"holder": "text"}),
                remove.clone(),
                json!({"holder": "text"}),
            ),
            (none.clone(), remove, none.clone()),
        ] {
            let mut expected = request(left);
            expected.as_object_mut().unwrap().remove("model");
            for sent in patched(&request(held.clone()), std::slice::from_ref(&patch)).await {
                assert_eq!(sent, expected, "{held} {patch:?}");
            }
        }
    }

    #[tokio::test]
    async fn patches_are_made_in_their_turn_with_the_model() {
        let dir = tempfile::tempdir().unwrap();
        let spool = Spool::new(dir.path().into());
        let body = request(json!({"thinking": {"type": "adaptive"},
            "output_config": {"effort": "xhigh", "format": {"type": "json_schema"}}}));
        let replay =
            Replay::capture_progress(Full::new(Bytes::from(body.to_string())), &spool, None)
                .await
                .unwrap();
        let patches = [
            Patch::Replace {
                member: "thinking",
                value: json!({"type": "disabled"}),
                added: true,
            },
            Patch::Remove {
                holder: "output_config",
                member: "effort",
            },
            Patch::Within {
                holder: "client_metadata",
                member: "id",
                text: "fixture".into(),
            },
        ];
        let (sent, _) = replay
            .rewritten("identity", Some("other-model"), &patches, None)
            .await
            .unwrap();
        let mut expected = request(json!({"model": "other-model",
            "thinking": {"type": "disabled"},
            "output_config": {"format": {"type": "json_schema"}},
            "client_metadata": {"id": "fixture"}}));
        assert_eq!(serde_json::from_slice::<Value>(&sent).unwrap(), expected);
        let (sent, address) = replay
            .rewritten(
                "identity",
                Some("other-model"),
                &patches,
                Some((VERTEX, "/v1/messages")),
            )
            .await
            .unwrap();
        assert_eq!(
            address.unwrap(),
            format!("{VERTEX}/models/other-model:rawPredict")
        );
        let mut sent: Value = serde_json::from_slice(&sent).unwrap();
        sent.as_object_mut().unwrap().remove("anthropic_version");
        expected.as_object_mut().unwrap().remove("model");
        assert_eq!(sent, expected);
    }

    #[tokio::test]
    async fn the_last_rewriting_is_kept_while_it_is_the_one_asked_for_and_small() {
        let dir = tempfile::tempdir().unwrap();
        let spool = Spool::new(dir.path().into());
        let capture = |text: usize| {
            let body = request(json!({"text": "x".repeat(text)})).to_string();
            Replay::capture_progress(Full::new(Bytes::from(body)), &spool, None)
        };
        let vertex = Some((VERTEX, "/v1/messages"));
        let patch = [Patch::Top {
            member: "reasoning_effort",
            text: "low".into(),
        }];
        let replay = capture(1).await.unwrap();
        let made = async |replay: &Replay, model, patches: &[Patch], vertex| {
            let (body, address) = replay
                .rewritten("identity", Some(model), patches, vertex)
                .await
                .unwrap();
            (body, address)
        };
        let (first, _) = made(&replay, "one", &[], None).await;
        let (again, _) = made(&replay, "one", &[], None).await;
        assert_eq!(first.as_ptr(), again.as_ptr());
        // Any part of what it is made of makes it another.
        let (other, _) = made(&replay, "two", &[], None).await;
        assert_ne!(first, other);
        let (patched, _) = made(&replay, "two", &patch, None).await;
        assert_ne!(other, patched);
        let (at_vertex, address) = made(&replay, "two", &patch, vertex).await;
        assert_ne!(patched, at_vertex);
        assert_eq!(
            made(&replay, "two", &patch, vertex).await.1,
            address,
            "the address is kept with it"
        );
        assert_eq!(made(&replay, "one", &[], None).await.0, first);
        let large = capture(MEMORY_LIMIT).await.unwrap();
        let (sent, _) = made(&large, "one", &[], None).await;
        assert!(large.rewritten.lock().is_none());
        assert_eq!(made(&large, "one", &[], None).await.0, sent);
    }
}
