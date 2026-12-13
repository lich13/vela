//! The endpoints a provider serves beside its chat models, and what a request
//! of one needs of its provider: Codex's images, and Gemini's embeddings,
//! files, uploads and cached contents. Each is a call of an ability
//! (`super::ability`): a provider set not to have it is never asked, and no
//! list of chat models stands in the way of a model that answers there.
//!
//! What a Gemini provider keeps for the client, a file or a cached content,
//! is its own (`super::resources`): a request that names one goes to it at
//! the address it was made at, and what made one is read for where it is.
//! An upload's bytes go on at an address of Vela's, which stands for the one
//! the provider gave: that one is a credential of its own, and is never
//! shown to the client. A file of DeepSeek's (`super::deepseek`) is kept the
//! same way: the upload that made it, the requests for it and the
//! conversations that name it go to the one provider.
use super::{
    ability::Needs,
    forward::{error, EntryKeyId},
    gemini,
    model::Ability,
    provider_protocol::Protocol,
    replay::{self, Replay, WireBody},
    resources::{self, Kind, Owner},
    ClientId, Gateway, Route,
};
use crate::{errors::code, storage::AppError, usage::model::Operation};
use bytes::Bytes;
use http_body_util::BodyExt;
use hyper::{header, http::request, http::response, Method, Response, StatusCode};
use serde::Deserialize;

/// Whether `path` is one of OpenAI's image endpoints, which Codex's image
/// tool calls: a generation, or an edit of images it is given.
fn images(path: &str) -> bool {
    matches!(
        path.trim_end_matches('/'),
        "/v1/images/generations" | "/v1/images/edits"
    )
}

/// Whether a request of `client` at `path` is in Gemini's protocol, as the
/// gateway routes it.
fn gemini_request(client: ClientId, path: &str) -> bool {
    if client == ClientId::Pi {
        Protocol::GeminiNative.accepts_pi(path)
    } else {
        gemini::request(client, path)
    }
}

/// What a request at `path` is counted as when it is a call of a model at an
/// endpoint of its own, and not a conversation: images made or edited, or
/// contents embedded. Both are priced by the model's own tokens.
pub(super) fn operation(client: ClientId, path: &str) -> Option<Operation> {
    if client == ClientId::Codex && images(path) {
        Some(Operation::ImageGeneration)
    } else if gemini_request(client, path) && gemini::embedding(path).is_some() {
        Some(Operation::Embedding)
    } else {
        None
    }
}

/// Whether a request counted as `operation` is a call of a model at an
/// endpoint beside the chat ones (`super::routing::Requirement::Endpoint`).
pub(super) fn endpoint(operation: Operation) -> bool {
    matches!(operation, Operation::ImageGeneration | Operation::Embedding)
}

/// `needs`, with what a request of `client` at `path` needs besides: the
/// ability that serves the endpoint it asks for, and those that keep what it
/// names.
pub(super) fn needs(
    client: ClientId,
    path: &str,
    needs: Needs,
    keeping: Option<&Keeping>,
) -> Needs {
    let needs = keeping.map_or(needs, |keeping| {
        keeping.needs.iter().fold(needs, Needs::with)
    });
    let ability = match operation(client, path) {
        Some(Operation::ImageGeneration) => Some(Ability::Images),
        Some(Operation::Embedding) => Some(Ability::Embeddings),
        _ if client == ClientId::Dsh => super::deepseek::ability(path),
        _ if !gemini_request(client, path) => None,
        _ if gemini::upload(path) => Some(Ability::Files),
        _ => match gemini::kept(path) {
            Some((gemini::Kept::Files, _)) => Some(Ability::Files),
            Some((gemini::Kept::CachedContents, _)) => Some(Ability::CachedContents),
            None => None,
        },
    };
    ability.map_or(needs, |ability| needs.with(ability))
}

/// The ability that keeps resources of `kind`.
fn keeps(kind: Kind) -> Ability {
    match kind {
        Kind::GeminiFile | Kind::DeepseekFile => Ability::Files,
        Kind::GeminiCache => Ability::CachedContents,
    }
}
/// Whether `name` is the name of a resource of `kind`.
fn named(kind: Kind, name: &str) -> bool {
    let kept = match kind {
        Kind::GeminiFile => gemini::Kept::Files,
        Kind::GeminiCache => gemini::Kept::CachedContents,
        Kind::DeepseekFile => return super::deepseek::file_id(name),
    };
    gemini::kept(&format!("/v1beta/{name}")) == Some((kept, Some(name.to_owned())))
}

/// The query member the address of an upload under way carries its token in.
const TOKEN: &str = "vela_upload";
/// The most bytes of an answer read for what it names.
const ANSWER_LIMIT: usize = 1024 * 1024;

/// An upload a request goes on with (`resume`).
#[derive(Clone)]
pub(super) struct Resumed {
    token: String,
    owner: Owner,
}

/// Points a request that goes on with an upload at the address its provider
/// gave for it, in place of Vela's that stood for that one; the answer to
/// it is to be read for the file it ends in. An upload that is not known, or
/// was started with another key, is refused.
pub(super) fn resume(gateway: &Gateway, parts: &mut request::Parts) -> Option<Response<WireBody>> {
    let path = parts.uri.path();
    if !gemini_request(gateway.client_id(), path) || !gemini::upload(path) {
        return None;
    }
    let token = url::form_urlencoded::parse(parts.uri.query().unwrap_or("").as_bytes())
        .find(|(key, _)| key == TOKEN)
        .map(|(_, token)| token.into_owned())?;
    let entry_key = parts
        .extensions
        .get::<EntryKeyId>()
        .map(|key| key.0.clone());
    let Some((uri, owner)) = gateway
        .0
        .resources
        .upload(&token, entry_key.as_deref())
        .and_then(|upload| Some((upload.target.parse::<hyper::Uri>().ok()?, upload.owner)))
    else {
        return Some(refused(resources::unavailable()));
    };
    parts.uri = uri;
    parts.extensions.insert(Resumed { token, owner });
    None
}
fn refused(e: AppError) -> Response<WireBody> {
    error(StatusCode::BAD_REQUEST, &e.code, &e.message)
}

/// What a Gemini request does with what its provider keeps for the client.
pub(super) struct Keeping {
    /// Where what the request names is kept: the one provider, at the one
    /// address, it may go to.
    pub owner: Option<Owner>,
    /// The abilities that keep what it names.
    needs: Needs,
    answer: Answer,
}
/// What the answer to a request is read for.
enum Answer {
    Nothing,
    /// An upload starts: the address the provider gives for its bytes is
    /// given as one of Vela's. An upload in one request is answered with
    /// its file.
    Upload,
    /// A file, uploaded or asked for; the token of the upload it ends.
    File(Option<String>),
    /// A cached content, made, renewed or asked for.
    Cache,
    /// A file of DeepSeek's, uploaded or asked for.
    DeepseekFile,
    /// What the request named is gone.
    Forget(Kind, String),
}

/// What a request may name in its body: a cached content, files among its
/// contents, and the same of the requests it holds.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Naming {
    #[serde(rename = "cachedContent", alias = "cached_content")]
    cached_content: Option<String>,
    contents: Vec<Content>,
    #[serde(rename = "systemInstruction", alias = "system_instruction")]
    system_instruction: Option<Content>,
    content: Option<Content>,
    requests: Vec<Naming>,
    #[serde(rename = "generateContentRequest", alias = "generate_content_request")]
    generate_content_request: Option<Box<Naming>>,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct Content {
    parts: Vec<Part>,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct Part {
    #[serde(rename = "fileData", alias = "file_data")]
    file_data: Option<FileData>,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct FileData {
    #[serde(rename = "fileUri", alias = "file_uri")]
    file_uri: Option<String>,
}
impl Naming {
    /// The words a body that names anything holds.
    const NEEDLES: &'static [&'static str] =
        &["fileUri", "file_uri", "cachedContent", "cached_content"];
    fn names(&self, into: &mut Vec<(Kind, String)>) {
        if let Some(name) = self
            .cached_content
            .as_deref()
            .filter(|name| named(Kind::GeminiCache, name))
        {
            into.push((Kind::GeminiCache, name.to_owned()));
        }
        let contents = self
            .contents
            .iter()
            .chain(&self.system_instruction)
            .chain(&self.content);
        for part in contents.flat_map(|content| &content.parts) {
            // Only a file of the Files API is the provider's: any other
            // address is read by whoever is asked.
            if let Some(name) = part
                .file_data
                .as_ref()
                .and_then(|file| file.file_uri.as_deref())
                .and_then(gemini::file_named)
            {
                into.push((Kind::GeminiFile, name));
            }
        }
        for request in self
            .requests
            .iter()
            .chain(self.generate_content_request.as_deref())
        {
            request.names(into);
        }
    }
}

/// What a Gemini request does with what its provider keeps: where what it
/// names is, and what its answer is read for. What it names and was never
/// seen made, or is kept by more than one provider, it cannot be sent with.
pub(super) async fn keeping(
    gateway: &Gateway,
    parts: &request::Parts,
    replay: &Replay,
) -> Result<Option<Keeping>, AppError> {
    let path = parts.uri.path();
    if gateway.client_id() == ClientId::Dsh {
        return deepseek_keeping(gateway, parts, replay).await;
    }
    if !gemini_request(gateway.client_id(), path) {
        return Ok(None);
    }
    if let Some(resumed) = parts.extensions.get::<Resumed>() {
        return Ok(Some(Keeping {
            owner: Some(resumed.owner.clone()),
            needs: Needs::NONE,
            answer: Answer::File(Some(resumed.token.clone())),
        }));
    }
    if gemini::upload(path) {
        return Ok(Some(Keeping {
            owner: None,
            needs: Needs::NONE,
            answer: Answer::Upload,
        }));
    }
    let answer = match gemini::kept(path) {
        Some((kept, Some(name))) => {
            let kind = match kept {
                gemini::Kept::Files => Kind::GeminiFile,
                gemini::Kept::CachedContents => Kind::GeminiCache,
            };
            let owner = gateway
                .0
                .resources
                .owner(kind, &name)
                .ok_or_else(resources::unavailable)?;
            let answer = if parts.method == Method::DELETE {
                Answer::Forget(kind, name)
            } else if path.ends_with(":download") {
                Answer::Nothing
            } else if kind == Kind::GeminiFile {
                Answer::File(None)
            } else {
                Answer::Cache
            };
            return Ok(Some(Keeping {
                owner: Some(owner),
                needs: Needs::NONE,
                answer,
            }));
        }
        Some((gemini::Kept::Files, None)) if parts.method == Method::POST => Answer::File(None),
        Some((gemini::Kept::CachedContents, None)) if parts.method == Method::POST => Answer::Cache,
        // A list is of the provider it is asked of.
        Some(_) => return Ok(None),
        None if parts.method == Method::POST && gemini::called(path).is_some() => Answer::Nothing,
        None => return Ok(None),
    };
    let encoding = parts
        .headers
        .get(header::CONTENT_ENCODING)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("identity");
    let mut names = Vec::new();
    if let Some(naming) = replay.read::<Naming>(encoding, Naming::NEEDLES).await {
        naming.names(&mut names);
    }
    let owner = owner(gateway, &names)?;
    if owner.is_none() && matches!(answer, Answer::Nothing) {
        return Ok(None);
    }
    Ok(Some(Keeping {
        owner,
        needs: names
            .iter()
            .fold(Needs::NONE, |needs, (kind, _)| needs.with(keeps(*kind))),
        answer,
    }))
}

/// The one provider that keeps everything named: `None` where nothing is.
/// What was never seen made, or is kept by more than one provider, the
/// request cannot be sent with.
fn owner(gateway: &Gateway, names: &[(Kind, String)]) -> Result<Option<Owner>, AppError> {
    let mut owner: Option<Owner> = None;
    for (kind, name) in names {
        let found = gateway
            .0
            .resources
            .owner(*kind, name)
            .ok_or_else(resources::unavailable)?;
        match &owner {
            // One provider keeps them all, at whichever of its addresses
            // the first was made at.
            Some(first) if first.provider != found.provider => {
                return Err(AppError::new(
                    code::RESOURCE_UNAVAILABLE,
                    "请求引用的资源分属不同供应商，请在同一供应商重新上传",
                ));
            }
            Some(_) => {}
            None => owner = Some(found),
        }
    }
    Ok(owner)
}

/// What a request of DSH's does with DeepSeek's files: an upload is read
/// for the file it made, a request for one goes where it is, and so does a
/// conversation that names one, read for the `file` parts of its messages.
async fn deepseek_keeping(
    gateway: &Gateway,
    parts: &request::Parts,
    replay: &Replay,
) -> Result<Option<Keeping>, AppError> {
    let path = parts.uri.path();
    match super::deepseek::files(path) {
        Some(Some(id)) => {
            let owner = gateway
                .0
                .resources
                .owner(Kind::DeepseekFile, id)
                .ok_or_else(resources::unavailable)?;
            let answer = match parts.method {
                Method::DELETE => Answer::Forget(Kind::DeepseekFile, id.to_owned()),
                Method::GET => Answer::DeepseekFile,
                _ => Answer::Nothing,
            };
            return Ok(Some(Keeping {
                owner: Some(owner),
                needs: Needs::NONE,
                answer,
            }));
        }
        Some(None) if parts.method == Method::POST => {
            return Ok(Some(Keeping {
                owner: None,
                needs: Needs::NONE,
                answer: Answer::DeepseekFile,
            }))
        }
        // A list is of the provider it is asked of.
        Some(None) => return Ok(None),
        None if parts.method == Method::POST
            && matches!(path, "/v1/chat/completions" | "/chat/completions") => {}
        None => return Ok(None),
    }
    let encoding = parts
        .headers
        .get(header::CONTENT_ENCODING)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("identity");
    let names: Vec<_> = replay
        .read::<super::deepseek::Conversation>(encoding, super::deepseek::Conversation::NEEDLES)
        .await
        .map(|conversation| {
            conversation
                .files()
                .map(|id| (Kind::DeepseekFile, id.to_owned()))
                .collect()
        })
        .unwrap_or_default();
    let Some(owner) = owner(gateway, &names)? else {
        return Ok(None);
    };
    Ok(Some(Keeping {
        owner: Some(owner),
        needs: Needs::NONE.with(Ability::Files),
        answer: Answer::Nothing,
    }))
}

/// Reads the answer to a request that does something with what its provider
/// keeps: where an upload goes on, which file or cached content it made or
/// renewed, what is gone. Whatever is kept is kept before the answer's last
/// byte is handed on, so that the client can name it as soon as it has it.
#[allow(clippy::too_many_arguments)]
pub(super) fn answered(
    gateway: &Gateway,
    keeping: Option<&Keeping>,
    route: &Route,
    status: StatusCode,
    request: &request::Parts,
    answer: &mut response::Parts,
    prefix: &[(hyper::body::Frame<Bytes>, bool, bool)],
    body: WireBody,
) -> WireBody {
    let Some(keeping) = keeping.filter(|_| status.is_success()) else {
        return body;
    };
    let owner = Owner::of(route);
    let kind = match &keeping.answer {
        Answer::Nothing => return body,
        Answer::Forget(kind, name) => {
            if let Err(error) = gateway.0.resources.forget(*kind, name) {
                unsaved(gateway, error);
            }
            return body;
        }
        Answer::Upload if answer.headers.contains_key("x-goog-upload-url") => {
            upload_started(gateway, owner, route, request, answer);
            return body;
        }
        Answer::Upload | Answer::File(_) => Kind::GeminiFile,
        Answer::Cache => Kind::GeminiCache,
        Answer::DeepseekFile => Kind::DeepseekFile,
    };
    let upload = match &keeping.answer {
        Answer::File(upload) => upload.clone(),
        _ => None,
    };
    let encoding = answer
        .headers
        .get(header::CONTENT_ENCODING)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("identity")
        .to_owned();
    let mut reading = Reading {
        gateway: gateway.clone(),
        owner,
        kind,
        upload,
        encoding,
        bytes: Vec::new(),
        done: false,
    };
    for (frame, ..) in prefix {
        if let Some(data) = frame.data_ref() {
            reading.feed(data);
        }
    }
    if reading.done {
        return body;
    }
    body.map_frame(move |frame| {
        if let Some(data) = frame.data_ref() {
            reading.feed(data);
        }
        frame
    })
    .boxed_unsync()
}

/// Says on the gateway's page that the record of what providers keep could
/// not be written: what changed holds for this run, and is lost with it.
fn unsaved(gateway: &Gateway, error: AppError) {
    gateway.0.inner.lock().error = Some(format!("资源归属记录保存失败：{}", error.message));
    gateway.changed();
}

/// Gives the client an address of Vela's for an upload's bytes, in place of
/// the provider's: the provider's address is kept here, for this upload, the
/// provider and the address it was started at, and the key it was started
/// with. An address of the provider's that is not Gemini's for uploads is
/// not given at all.
fn upload_started(
    gateway: &Gateway,
    owner: Owner,
    route: &Route,
    request: &request::Parts,
    answer: &mut response::Parts,
) {
    let given = answer
        .headers
        .remove("x-goog-upload-url")
        .and_then(|value| value.to_str().ok().map(str::to_owned));
    // Where the upload may be cancelled is the provider's alone as well.
    answer.headers.remove("x-goog-upload-control-url");
    let Some(target) = given.and_then(|given| upload_target(&given, &route.provider.base_url))
    else {
        return;
    };
    let path = target.split('?').next().unwrap_or_default().to_owned();
    let entry_key = request
        .extensions
        .get::<EntryKeyId>()
        .map(|key| key.0.as_str());
    let token = gateway.0.resources.open_upload(owner, target, entry_key);
    // The client reached Vela at the host it named; failing one, at the
    // listener's own address.
    let authority = request
        .headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
        .and_then(|host| host.parse::<hyper::http::uri::Authority>().ok())
        .map(|authority| authority.to_string())
        .or_else(|| {
            gateway
                .try_listener_view()
                .ok()
                .map(|listener| format!("127.0.0.1:{}", listener.port))
        });
    if let Some(value) = authority.and_then(|authority| {
        format!("http://{authority}{path}?{TOKEN}={token}")
            .parse()
            .ok()
    }) {
        answer.headers.insert("x-goog-upload-url", value);
    }
}

/// The path and query of the provider's address for an upload's bytes, as
/// they follow where its API is (`gemini::target` puts them back after the
/// address the upload was started at). An address of another host is taken
/// to be on the same path there, as pi takes it.
fn upload_target(given: &str, base: &str) -> Option<String> {
    let base = url::Url::parse(base).ok()?;
    let given = url::Url::parse(given).or_else(|_| base.join(given)).ok()?;
    let path = given.path();
    let path = path
        .strip_prefix(gemini::prefix(base.path()))
        .filter(|rest| rest.starts_with("/upload/"))
        .unwrap_or(path);
    if !gemini::upload(path) {
        return None;
    }
    let query: Vec<_> = given
        .query_pairs()
        .filter(|(key, _)| !matches!(key.as_ref(), "key" | "api_key" | TOKEN))
        .collect();
    let mut target = path.to_owned();
    if !query.is_empty() {
        target.push('?');
        target.push_str(
            &url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs(query)
                .finish(),
        );
    }
    Some(target)
}

/// What an answer says of a file or a cached content. DeepSeek names its
/// file by `id`, and says when it expires in `expires_at`: seconds since
/// the epoch, or a time in Anthropic's shape.
#[derive(Deserialize)]
struct Resource {
    name: Option<String>,
    id: Option<String>,
    expires_at: Option<serde_json::Value>,
    #[serde(rename = "expirationTime")]
    expiration_time: Option<String>,
    #[serde(rename = "expireTime")]
    expire_time: Option<String>,
    /// An upload's answer holds its file.
    file: Option<Box<Resource>>,
}
/// An answer read as it is handed on, until it is whole.
struct Reading {
    gateway: Gateway,
    owner: Owner,
    kind: Kind,
    upload: Option<String>,
    encoding: String,
    bytes: Vec<u8>,
    done: bool,
}
impl Reading {
    fn feed(&mut self, data: &[u8]) {
        if self.done {
            return;
        }
        if self.bytes.len() + data.len() > ANSWER_LIMIT {
            self.done = true;
            self.bytes = Vec::new();
            return;
        }
        self.bytes.extend_from_slice(data);
        let Ok(text) = replay::decode_prefix(&self.bytes, &self.encoding, ANSWER_LIMIT) else {
            return;
        };
        let Ok(resource) = serde_json::from_slice::<Resource>(&text) else {
            return;
        };
        self.done = true;
        self.bytes = Vec::new();
        let resource = match resource.file {
            Some(file) => *file,
            None => resource,
        };
        let name = if self.kind == Kind::DeepseekFile {
            resource.id
        } else {
            resource.name
        };
        let Some(name) = name.filter(|name| named(self.kind, name)) else {
            return;
        };
        let expires = resource
            .expire_time
            .or(resource.expiration_time)
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(&at).ok())
            .and_then(|at| u64::try_from(at.timestamp_millis()).ok())
            .or_else(|| match resource.expires_at? {
                serde_json::Value::Number(at) => at.as_u64()?.checked_mul(1000),
                serde_json::Value::String(at) => chrono::DateTime::parse_from_rfc3339(&at)
                    .ok()
                    .and_then(|at| u64::try_from(at.timestamp_millis()).ok()),
                _ => None,
            })
            .unwrap_or_else(|| {
                crate::storage::now_ms().max(0) as u64 + self.kind.life().as_millis() as u64
            });
        if let Err(error) =
            self.gateway
                .0
                .resources
                .bind(self.kind, &name, self.owner.clone(), expires)
        {
            unsaved(&self.gateway, error);
        }
        if let Some(token) = self.upload.take() {
            self.gateway.0.resources.close_upload(&token);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_endpoint_needs_its_own_ability_and_a_conversation_none() {
        let of = |client, path| needs(client, path, Needs::NONE, None);
        assert_eq!(
            of(ClientId::Codex, "/v1/images/generations"),
            Needs::of(&[Ability::Images])
        );
        assert_eq!(
            of(ClientId::Codex, "/v1/images/edits"),
            Needs::of(&[Ability::Images])
        );
        for client in [ClientId::Agy, ClientId::Pi] {
            assert_eq!(
                of(client, "/v1beta/models/m:embedContent"),
                Needs::of(&[Ability::Embeddings])
            );
            assert_eq!(
                of(client, "/v1beta/models/m:batchEmbedContents"),
                Needs::of(&[Ability::Embeddings])
            );
            assert_eq!(of(client, "/v1beta/files"), Needs::of(&[Ability::Files]));
            assert_eq!(
                of(client, "/upload/v1beta/files"),
                Needs::of(&[Ability::Files])
            );
            assert_eq!(
                of(client, "/v1beta/cachedContents/fixture"),
                Needs::of(&[Ability::CachedContents])
            );
            assert_eq!(of(client, "/v1beta/models/m:generateContent"), Needs::NONE);
        }
        // Another client's paths of the same name are none of these.
        assert_eq!(of(ClientId::Claude, "/v1/images/generations"), Needs::NONE);
        assert_eq!(of(ClientId::Codex, "/v1/files"), Needs::NONE);
        assert_eq!(of(ClientId::Pi, "/v1/files"), Needs::NONE);
        assert_eq!(of(ClientId::Codex, "/v1/responses"), Needs::NONE);
        // What the request already needs stays.
        assert_eq!(
            needs(
                ClientId::Codex,
                "/v1/images/edits",
                Needs::of(&[Ability::HostedSearch]),
                None
            ),
            Needs::of(&[Ability::HostedSearch, Ability::Images])
        );
        assert_eq!(
            operation(ClientId::Codex, "/v1/images/generations"),
            Some(Operation::ImageGeneration)
        );
        assert_eq!(
            operation(ClientId::Agy, "/v1/models/m:embedContent"),
            Some(Operation::Embedding)
        );
        assert_eq!(
            operation(ClientId::Agy, "/v1beta/models/m:countTokens"),
            None
        );
        assert!(endpoint(Operation::Embedding) && !endpoint(Operation::Model));
    }

    #[test]
    fn an_upload_or_what_makes_a_resource_is_never_sent_twice() {
        use super::super::routing::{repeatable, resource};
        for (method, path, again) in [
            (Method::POST, "/upload/v1beta/files", false),
            (Method::PUT, "/upload/v1beta/files", false),
            (Method::POST, "/v1beta/cachedContents", false),
            (Method::PATCH, "/v1beta/cachedContents/fixture", false),
            (Method::POST, "/v1beta/files", false),
            (Method::GET, "/v1beta/files/fixture", true),
            (Method::DELETE, "/v1beta/cachedContents/fixture", true),
            (Method::POST, "/v1beta/models/m:embedContent", true),
            (Method::POST, "/v1beta/models/m:batchEmbedContents", true),
        ] {
            assert_eq!(
                repeatable(ClientId::Agy, &method, path),
                again,
                "{method} {path}"
            );
        }
        // What is kept is a resource; a call of a model is none.
        assert!(resource(&Method::PUT, "/upload/v1beta/files"));
        assert!(resource(&Method::GET, "/v1beta/cachedContents"));
        assert!(!resource(&Method::POST, "/v1beta/models/m:embedContent"));
    }

    #[test]
    fn an_upload_goes_on_at_the_path_its_provider_gave_after_where_its_api_is() {
        for (given, base, target) in [
            (
                "https://upload.example.invalid/upload/v1beta/files?upload_id=x&upload_protocol=resumable",
                "https://relay.example.invalid/api/v1beta",
                Some("/upload/v1beta/files?upload_id=x&upload_protocol=resumable"),
            ),
            // A relay's own address has its prefix, which the provider's
            // address is put after again.
            (
                "https://relay.example.invalid/api/upload/v1beta/files?upload_id=x&key=secret",
                "https://relay.example.invalid/api",
                Some("/upload/v1beta/files?upload_id=x"),
            ),
            (
                "/upload/v1alpha/files?upload_id=x",
                "https://relay.example.invalid",
                Some("/upload/v1alpha/files?upload_id=x"),
            ),
            ("https://upload.example.invalid/elsewhere?upload_id=x", "https://relay.example.invalid", None),
            ("https://upload.example.invalid/upload/v1/files", "https://relay.example.invalid", None),
        ] {
            assert_eq!(upload_target(given, base).as_deref(), target, "{given}");
        }
    }
}
