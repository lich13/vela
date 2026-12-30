//! Gemini wire protocol. Requests and responses remain native: only the
//! address, the credential and what one kind of upstream refuses change.
use hyper::Uri;

const VERSIONS: [&str; 3] = ["/v1beta", "/v1alpha", "/v1"];

pub fn path(path: &str) -> &str {
    for version in VERSIONS {
        if let Some(rest) = path.strip_prefix(version).filter(|s| s.starts_with('/')) {
            return rest;
        }
    }
    path
}
/// A call of one of the provider's models: the model and the method after
/// the colon.
fn call(pathname: &str) -> Option<(&str, &str)> {
    let (name, operation) = path(pathname).strip_prefix("/models/")?.rsplit_once(':')?;
    valid_model(name).then_some((name, operation))
}
/// The model a call to generate with names: what is generated, streamed or
/// counted.
pub fn model(pathname: &str) -> Option<String> {
    call(pathname)
        .filter(|(_, operation)| {
            matches!(
                *operation,
                "generateContent" | "streamGenerateContent" | "countTokens"
            )
        })
        .map(|(name, _)| name.to_owned())
}
/// The model a call to embed with names: `:embedContent`, or
/// `:batchEmbedContents` for many contents at once.
pub fn embedding(pathname: &str) -> Option<String> {
    call(pathname)
        .filter(|(_, operation)| matches!(*operation, "embedContent" | "batchEmbedContents"))
        .map(|(name, _)| name.to_owned())
}
/// The model any call of one names, to generate with or to embed with.
pub fn called(pathname: &str) -> Option<String> {
    model(pathname).or_else(|| embedding(pathname))
}
/// What the provider keeps for the client beside its models.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// Files uploaded to it, named `files/<id>`.
    Files,
    /// Contents cached with it, named `cachedContents/<id>`.
    CachedContents,
}
/// The versions of the API that keep files and cached contents.
const KEEPING: [&str; 2] = ["/v1beta", "/v1alpha"];
/// What `pathname` asks of what the provider keeps: the collection
/// (`None`), or one of it by its name. A file may be asked for its bytes,
/// `files/<id>:download`. Only the beta versions keep anything.
pub fn kept(pathname: &str) -> Option<(Kept, Option<String>)> {
    let rest = KEEPING.iter().find_map(|v| pathname.strip_prefix(v))?;
    for (kind, collection) in [
        (Kept::Files, "/files"),
        (Kept::CachedContents, "/cachedContents"),
    ] {
        let Some(after) = rest.strip_prefix(collection) else {
            continue;
        };
        if after.is_empty() {
            return Some((kind, None));
        }
        let id = after.strip_prefix('/')?;
        let id = match (kind, id.split_once(':')) {
            (Kept::Files, Some((id, "download"))) => id,
            (_, Some(_)) => return None,
            (_, None) => id,
        };
        let valid = !id.is_empty()
            && id.len() <= 256
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_');
        return valid.then(|| (kind, Some(format!("{}/{id}", &collection[1..]))));
    }
    None
}
/// The file a `fileUri` names when it is one of the Files API's, as an
/// upload is answered with: `https://<host>/<version>/files/<id>`, or the
/// name `files/<id>` itself. Any other address (a page, a video, a bucket)
/// names no file the provider keeps.
pub fn file_named(uri: &str) -> Option<String> {
    let path = if uri.starts_with("files/") {
        format!("/v1beta/{uri}")
    } else {
        let url = url::Url::parse(uri).ok()?;
        if !matches!(url.scheme(), "http" | "https") || url.query().is_some() {
            return None;
        }
        url.path().to_owned()
    };
    let mut segments = path.rsplit('/');
    let (id, files, version) = (segments.next()?, segments.next()?, segments.next()?);
    if files != "files" || !VERSIONS.iter().any(|v| v[1..] == *version) {
        return None;
    }
    match kept(&format!("/v1beta/files/{id}")) {
        Some((Kept::Files, name)) => name,
        _ => None,
    }
}
/// Gemini's address for uploading a file, `/upload/<version>/files`, the
/// version included.
pub fn upload(pathname: &str) -> bool {
    pathname
        .strip_prefix("/upload")
        .is_some_and(|rest| KEEPING.iter().any(|v| rest == format!("{v}/files")))
}
/// Whether a list of every maker's models names one of Gemini's with
/// `model`. A list in OpenAI's form says nothing of the protocol a model
/// answers, and a relay's holds whatever it relays.
pub fn named(model: &str) -> bool {
    model.to_ascii_lowercase().contains("gemini")
}
pub fn valid_model(model: &str) -> bool {
    !model.is_empty()
        && model.len() <= 256
        && model
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}
pub fn accepts(pathname: &str) -> bool {
    path(pathname) == "/models"
        || called(pathname).is_some()
        || path(pathname)
            .strip_prefix("/models/")
            .is_some_and(valid_model)
        || kept(pathname).is_some()
        || upload(pathname)
}
/// Whether a request of `client` at `pathname` is in Gemini's protocol: one at
/// Gemini's paths, of a client whose providers may speak it.
pub fn request(client: super::ClientId, pathname: &str) -> bool {
    client.speaks_gemini() && accepts(pathname)
}
/// Whether a provider is asked of its models: for its list, or of one.
pub fn asks_models(method: &hyper::Method, pathname: &str) -> bool {
    *method == hyper::Method::GET
        && path(pathname)
            .strip_prefix("/models")
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}
/// The model list itself, which the gateway answers for its client.
pub fn listing(pathname: &str) -> bool {
    path(pathname) == "/models"
}
pub fn streams(pathname: &str) -> bool {
    pathname.ends_with(":streamGenerateContent")
}
pub fn counts(pathname: &str) -> bool {
    pathname.ends_with(":countTokens")
}
/// Antigravity's background metric calls, `POST /v1beta:<method>`. A gateway
/// is asked to answer them, not to pass them on.
pub fn telemetry(pathname: &str) -> bool {
    VERSIONS.iter().any(|version| {
        pathname
            .strip_prefix(version)
            .is_some_and(|rest| rest.starts_with(':'))
    })
}
/// A Vertex AI address names the publisher, and its models hang directly
/// under it: `…/v1/publishers/google`, with or without a project and location
/// before the publisher.
pub fn vertex(base: &str) -> bool {
    url::Url::parse(base).is_ok_and(|url| {
        url.path()
            .trim_end_matches('/')
            .ends_with("/publishers/google")
    })
}
/// The path of a saved address without the API version it ends in: what an
/// address of Gemini's own is put after.
pub fn prefix(base_path: &str) -> &str {
    let base_path = base_path.trim_end_matches('/');
    VERSIONS
        .into_iter()
        .find_map(|v| base_path.strip_suffix(v))
        .unwrap_or(base_path)
}
pub fn target(base: &str, incoming: &Uri) -> Result<Uri, Box<dyn std::error::Error + Send + Sync>> {
    if !accepts(incoming.path()) {
        return Err("不支持的 Gemini 接口".into());
    }
    let mut url = url::Url::parse(base)?;
    let base_path = url.path().trim_end_matches('/').to_owned();
    // An upload goes to the same address with `/upload` before its version.
    let (upload, incoming_path) = if upload(incoming.path()) {
        ("/upload", &incoming.path()["/upload".len()..])
    } else {
        ("", incoming.path())
    };
    let rest = path(incoming_path);
    if vertex(base) {
        if !upload.is_empty() || kept(incoming_path).is_some() {
            return Err("Vertex AI 没有 Gemini 的文件与缓存接口".into());
        }
        // The address carries Vertex AI's own API version.
        url.set_path(&format!("{base_path}{rest}"));
    } else {
        let version = VERSIONS
            .into_iter()
            .find(|v| incoming_path.starts_with(&format!("{v}/")))
            .unwrap_or("/v1beta");
        url.set_path(&format!("{}{upload}{version}{rest}", prefix(&base_path)));
    }
    // A downstream key must never survive upstream authentication.
    let query: Vec<_> = url::form_urlencoded::parse(incoming.query().unwrap_or("").as_bytes())
        .filter(|(k, _)| k != "key" && k != "api_key")
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    url.set_query(None);
    if !query.is_empty() {
        url.query_pairs_mut().extend_pairs(query);
    }
    Ok(url.as_str().parse()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sent(base: &str, incoming: &str) -> String {
        target(base, &incoming.parse().unwrap())
            .unwrap()
            .to_string()
    }
    #[test]
    fn native_paths_keep_prefix_and_strip_downstream_credentials() {
        let incoming =
            "/v1beta/models/gemini-fixture:streamGenerateContent?alt=sse&key=fixture-local";
        assert_eq!(
            sent("https://example.invalid/api/v1beta", incoming),
            "https://example.invalid/api/v1beta/models/gemini-fixture:streamGenerateContent?alt=sse"
        );
        // A saved address ends in the `/v1` every provider is given.
        assert_eq!(
            sent("https://example.invalid/v1", "/v1beta/models?pageSize=1000"),
            "https://example.invalid/v1beta/models?pageSize=1000"
        );
        assert_eq!(
            model(incoming.split('?').next().unwrap()).as_deref(),
            Some("gemini-fixture")
        );
        assert!(!accepts("/v1beta/models/x:delete"));
        assert!(!valid_model("../escape"));
    }
    #[test]
    fn vertex_addresses_keep_their_version_and_publisher() {
        let incoming = "/v1beta/models/gemini-fixture:streamGenerateContent?alt=sse";
        for base in [
            "https://example.invalid/v1/publishers/google",
            "https://example.invalid/v1/projects/fixture/locations/global/publishers/google/",
        ] {
            assert!(vertex(base));
            assert_eq!(
                sent(base, incoming),
                format!(
                    "{}/models/gemini-fixture:streamGenerateContent?alt=sse",
                    base.trim_end_matches('/')
                )
            );
        }
        assert!(!vertex("https://example.invalid/v1beta"));
        assert!(!vertex("https://example.invalid/v1/publishers/anthropic"));
    }
    #[test]
    fn embeddings_files_and_caches_are_gemini_s_and_an_upload_keeps_one_version() {
        assert_eq!(
            embedding("/v1beta/models/gemini-embedding-fixture:embedContent").as_deref(),
            Some("gemini-embedding-fixture")
        );
        assert_eq!(
            called("/v1/models/gemini-embedding-fixture:batchEmbedContents").as_deref(),
            Some("gemini-embedding-fixture")
        );
        // An embedding is no generation: nothing streams or is held for it.
        assert_eq!(model("/v1beta/models/m:embedContent"), None);
        assert_eq!(embedding("/v1beta/models/m:generateContent"), None);
        assert_eq!(kept("/v1beta/files"), Some((Kept::Files, None)));
        assert_eq!(
            kept("/v1beta/files/abc-123"),
            Some((Kept::Files, Some("files/abc-123".into())))
        );
        assert_eq!(
            kept("/v1beta/files/abc-123:download"),
            Some((Kept::Files, Some("files/abc-123".into())))
        );
        assert_eq!(
            kept("/v1beta/cachedContents/fixture"),
            Some((Kept::CachedContents, Some("cachedContents/fixture".into())))
        );
        for refused in [
            "/v1beta/files/..",
            "/v1beta/files/a/b",
            "/v1beta/files:register",
            "/v1beta/cachedContents/x:download",
            "/v1beta/filesx",
            // The stable versions keep nothing.
            "/v1/files",
            "/v1/cachedContents/fixture",
            "/files",
        ] {
            assert_eq!(kept(refused), None, "{refused}");
            assert!(!accepts(refused), "{refused}");
        }
        assert!(upload("/upload/v1beta/files") && !upload("/upload/v1beta/files/x"));
        for (uri, named) in [
            (
                "https://example.invalid/v1beta/files/abc-1",
                Some("files/abc-1"),
            ),
            (
                "https://example.invalid/relay/v1/files/abc",
                Some("files/abc"),
            ),
            ("files/abc", Some("files/abc")),
            ("https://example.invalid/files/abc", None),
            ("https://example.invalid/v1beta/files/abc?x=1", None),
            ("https://www.example.invalid/watch?v=abc", None),
            ("gs://bucket/v1beta/files/abc", None),
            ("https://example.invalid/v1beta/files/..", None),
        ] {
            assert_eq!(file_named(uri).as_deref(), named, "{uri}");
        }
        for path in [
            "/v1beta/models/m:embedContent",
            "/v1beta/files",
            "/v1beta/cachedContents/fixture",
            "/upload/v1beta/files",
        ] {
            assert!(accepts(path), "{path}");
        }
        // The upload address is the API's with `/upload` before the version,
        // never a second version after the one the provider's address has.
        assert_eq!(
            sent(
                "https://example.invalid/api/v1beta",
                "/upload/v1beta/files?upload_id=fixture&key=fixture-local"
            ),
            "https://example.invalid/api/upload/v1beta/files?upload_id=fixture"
        );
        assert_eq!(
            sent("https://example.invalid", "/upload/v1beta/files"),
            "https://example.invalid/upload/v1beta/files"
        );
        assert_eq!(
            sent("https://example.invalid/v1", "/v1alpha/files/abc"),
            "https://example.invalid/v1alpha/files/abc"
        );
        // Vertex AI keeps neither.
        let vertex = "https://example.invalid/v1/publishers/google";
        assert!(target(vertex, &"/upload/v1beta/files".parse().unwrap()).is_err());
        assert!(target(vertex, &"/v1beta/cachedContents".parse().unwrap()).is_err());
        assert_eq!(
            sent(vertex, "/v1beta/models/m:embedContent"),
            format!("{vertex}/models/m:embedContent")
        );
    }
    #[test]
    fn metric_calls_are_told_from_model_calls() {
        assert!(telemetry("/v1beta:recordMetrics"));
        assert!(telemetry("/v1:any"));
        assert!(!telemetry("/v1beta/models/gemini-fixture:generateContent"));
        assert!(!telemetry("/v1beta"));
        assert!(listing("/v1beta/models") && !listing("/v1beta/models/gemini-fixture"));
        assert!(streams(
            "/v1beta/models/gemini-fixture:streamGenerateContent"
        ));
        assert!(counts("/v1beta/models/gemini-fixture:countTokens"));
    }
}
