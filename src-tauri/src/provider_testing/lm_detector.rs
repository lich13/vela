//! Fixed LM Detector SDK and paired public data. Network access is explicit here.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use sha1::{Digest, Sha1};
use std::io::{Read, Write};

const BUNDLE: &[u8] = include_bytes!("../../resources/lm-detector/bundle.json.gz");
const MANIFEST: &str = include_str!("../../resources/lm-detector/manifest.json");
const LIMIT: u64 = 32 * 1024 * 1024;
const CACHE: &str = "lm-detector.json.gz";
#[derive(serde::Serialize, serde::Deserialize)]
struct Bundle {
    revision: String,
    bank: Value,
    detector: String,
    tokenizer: Value,
    /// Upstream's scoring files at `revision`, each under its git blob id.
    algorithm: Value,
    /// Upstream's SDK version at `revision`, which a bundle from before
    /// v0.64.0 does not name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sdk: Option<String>,
}
pub(super) struct Resource {
    pub detector: lmfpd::Detector,
    pub tokenizer: Option<tokenizer::Bank>,
    metadata: Value,
}
impl Resource {
    /// What a job records of the bank it runs on and a report of the one
    /// that scored it: the data, and how this build stands to the files
    /// upstream scored it with.
    pub fn version(&self) -> Value {
        let mut version = self.metadata["version"].clone();
        version["compat"] = self.metadata["compat"].clone();
        version
    }
    pub fn analyze(&self, outputs: &[lmfpd::Output]) -> Result<Value> {
        if outputs.is_empty() {
            return Ok(Value::Null);
        }
        let report = self
            .detector
            .analyze(outputs, false)
            .map_err(|_| failure("LM Detector 评分失败"))?;
        let mut value = serde_json::to_value(report).map_err(|_| failure("指纹结果无法读取"))?;
        value["bank_version"] = self.version();
        Ok(value)
    }
}
/// Whether a report was scored by the files upstream scored its data with.
/// One that says nothing of it is from before the two could differ.
pub(super) fn scored_as_upstream(report: &Value) -> bool {
    report["bank_version"]["compat"]["exact"] != false
}
#[cfg(test)]
fn unpack(raw: &[u8]) -> Result<Bundle> {
    let bytes = decompress_bounded(raw)?;
    let bundle: Bundle =
        serde_json::from_slice(&bytes).map_err(|_| failure("指纹资源包格式无效"))?;
    validate(&bundle.revision)?;
    Ok(bundle)
}
#[cfg(test)]
fn metadata(bundle: &Bundle, updated: bool) -> Value {
    json!({
        "version": {"revision": bundle.revision, "built_at": bundle.bank["built_at"]},
        "compat": compat(&bundle.algorithm, bundle.sdk.as_deref()),
        "source": if updated { "cache" } else { "builtin" },
        "models": bundle.bank["models"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| json!({"id": m["id"], "name": m["display_name"]}))
            .collect::<Vec<_>>(),
        "updating": false,
        "error": null,
    })
}
/// The id git gives a file of these bytes, which is how upstream's tree names it.
fn git_blob_digest(raw: &[u8]) -> String {
    let mut hash = Sha1::new();
    hash.update(format!("blob {}\0", raw.len()));
    hash.update(raw);
    format!("{:x}", hash.finalize())
}
fn decompress_bounded(raw: &[u8]) -> Result<Vec<u8>> {
    if raw.len() as u64 > LIMIT {
        return Err(failure("指纹资源包过大"));
    }
    let mut bytes = Vec::new();
    GzDecoder::new(raw)
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| failure("指纹资源包无法解压"))?;
    if bytes.len() as u64 > LIMIT {
        return Err(failure("指纹资源包过大"));
    }
    Ok(bytes)
}
/// Whether a bundle names the commit it was built from. What it holds is
/// for the loader to read or refuse: upstream's data says of itself which
/// layout it has, and its bank and detector name each other.
fn validate(revision: &str) -> Result<()> {
    if revision.len() != 40 || !revision.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(failure("指纹资源包格式无效"));
    }
    Ok(())
}
/// Whether a file of upstream's decides how a reply is scored. Of its SDK,
/// the entry point, loader and error type are this build's own or unread by
/// the scoring, and the transport is left out; of the shared sources, the
/// tokenizer's are the ones ported here.
fn scored(path: &str) -> bool {
    match path.strip_prefix("sdk/rust/src/") {
        Some(file) => !["data.rs", "error.rs", "lib.rs", "request.rs", "sample.rs"].contains(&file),
        None => path.starts_with("shared/tokenizer-") && path.ends_with(".ts"),
    }
}
/// How this build's scoring stands to upstream's at a bundle's revision.
/// The two agree with the very files upstream scored the data with, in the
/// SDK version this build pins: the version stands for the SDK's files no
/// id is pinned of, its entry point and loader, which this build has its
/// own of. With other files, another version, or none named (a bundle from
/// before v0.64.0 lists the files of the build that wrote it and no SDK
/// version) the data still loads and is scored, by the SDK this build
/// pins, and what a report then says is no ground to take a provider out
/// of the queue.
fn compat(algorithm: &Value, sdk: Option<&str>) -> Value {
    let manifest: Value = serde_json::from_str(MANIFEST).expect("bundled lm-detector manifest");
    let upstream: serde_json::Map<_, _> = algorithm
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(path, _)| scored(path))
        .map(|(path, hash)| (path.clone(), hash.clone()))
        .collect();
    let exact = manifest["algorithm"].as_object() == Some(&upstream)
        && sdk.is_some_and(|sdk| manifest["sdk"] == sdk);
    json!({
        "exact": exact,
        "sdk": manifest["sdk"],
        "upstreamSdk": sdk,
    })
}
#[derive(serde::Deserialize)]
struct BankModelSummary {
    #[serde(default)]
    id: Value,
    #[serde(default)]
    display_name: Value,
}
#[derive(serde::Deserialize)]
struct BankHeaderSummary {
    #[serde(default)]
    built_at: Value,
    #[serde(default)]
    models: Vec<BankModelSummary>,
}
fn metadata_from_bank_raw(
    revision: &str,
    bank_raw: &str,
    compat: Value,
    updated: bool,
) -> Result<Value> {
    let header: BankHeaderSummary =
        serde_json::from_str(bank_raw).map_err(|_| failure("指纹资源包格式无效"))?;
    Ok(json!({
        "version": {"revision": revision, "built_at": header.built_at},
        "compat": compat,
        "source": if updated { "cache" } else { "builtin" },
        "models": header.models.into_iter().map(|m| json!({"id": m.id, "name": m.display_name})).collect::<Vec<_>>(),
        "updating": false,
        "error": null,
    }))
}
fn unpack_metadata(raw: &[u8], updated: bool) -> Result<Value> {
    #[derive(serde::Deserialize)]
    struct Metadata {
        revision: String,
        bank: Box<serde_json::value::RawValue>,
        algorithm: Value,
        #[serde(default)]
        sdk: Option<String>,
        // Full detector/tokenizer validation remains in the detection loader.
        #[serde(rename = "detector")]
        _detector: serde::de::IgnoredAny,
        #[serde(rename = "tokenizer")]
        _tokenizer: serde::de::IgnoredAny,
    }
    if raw.len() as u64 > LIMIT {
        return Err(failure("指纹资源包过大"));
    }
    let mut reader = std::io::BufReader::new(GzDecoder::new(raw).take(LIMIT + 1));
    let parsed = serde_json::from_reader::<_, Metadata>(&mut reader);
    if reader.get_ref().limit() == 0 {
        return Err(failure("指纹资源包过大"));
    }
    let Metadata {
        revision,
        bank,
        algorithm,
        sdk,
        _detector: _,
        _tokenizer: _,
    } = parsed.map_err(|e| {
        failure(if e.is_io() {
            "指纹资源包无法解压"
        } else {
            "指纹资源包格式无效"
        })
    })?;
    validate(&revision)?;
    metadata_from_bank_raw(
        &revision,
        bank.get(),
        compat(&algorithm, sdk.as_deref()),
        updated,
    )
}
fn builtin_metadata() -> Value {
    let manifest: Value = serde_json::from_str(MANIFEST).expect("bundled lm-detector manifest");
    json!({
        "version": {
            "revision": manifest["revision"],
            "built_at": manifest["built_at"],
        },
        "compat": compat(&manifest["algorithm"], manifest["sdk"].as_str()),
        "source": "builtin",
        "models": manifest["models"],
        "updating": false,
        "error": null,
    })
}
/// Whether the bundle built into this binary was built after a cached one.
fn superseded(built_at: &Value) -> bool {
    let parse = |value: &Value| chrono::DateTime::parse_from_rfc3339(compat::string(value)).ok();
    let manifest: Value = serde_json::from_str(MANIFEST).expect("bundled lm-detector manifest");
    parse(&manifest["built_at"])
        .zip(parse(built_at))
        .is_some_and(|(bundled, cached)| bundled > cached)
}
fn load_or_fallback(directory: &Path, need_tokenizer: bool) -> Result<Resource> {
    let cache = directory.join(CACHE);
    if let Ok(Some(raw)) = storage::read_bounded(&cache, LIMIT) {
        if let Ok(resource) = load_with(&raw, true, need_tokenizer) {
            if !superseded(&resource.metadata["version"]["built_at"]) {
                return Ok(resource);
            }
        }
        // A damaged download, one this build cannot read, or one built before
        // the bundled data can only be fetched again: keeping it would be
        // read and refused (or hide newer bundled models) at every start.
        let _ = std::fs::remove_file(&cache);
    }
    load_with(BUNDLE, false, need_tokenizer)
}
pub fn initial_status(directory: &Path) -> Value {
    let cache = directory.join(CACHE);
    if let Ok(Some(raw)) = storage::read_bounded(&cache, LIMIT) {
        if let Ok(value) = unpack_metadata(&raw, true) {
            if !superseded(&value["version"]["built_at"]) {
                return value;
            }
        }
        let _ = std::fs::remove_file(&cache);
    }
    builtin_metadata()
}
pub(super) fn status(data: &mut Data) -> Value {
    let mut value = data.ensure_lm_status();
    let saved = &data.saved.lm_bank;
    value["checkedAt"] = json!(saved.checked_at);
    value["updatedAt"] = json!(saved.updated_at);
    value["updating"] = data.lm_updating.into();
    value["result"] = json!(saved.result);
    value["error"] = data
        .lm_error
        .as_ref()
        .or(saved.error.as_ref())
        .map(|error| json!(error))
        .unwrap_or_else(|| value["error"].clone());
    if data.lm_updating {
        value["error"] = Value::Null;
        value["result"] = Value::Null;
    }
    value
}
fn load_with(raw: &[u8], updated: bool, need_tokenizer: bool) -> Result<Resource> {
    #[derive(serde::Deserialize)]
    struct RawBundle<'a> {
        revision: String,
        #[serde(borrow)]
        bank: &'a serde_json::value::RawValue,
        // Read where it lies: base64 has nothing to unescape, and a copy of
        // it would be another 9 MB.
        #[serde(borrow)]
        detector: std::borrow::Cow<'a, str>,
        #[serde(borrow)]
        tokenizer: &'a serde_json::value::RawValue,
        algorithm: Value,
        #[serde(default)]
        sdk: Option<String>,
    }
    let bytes = decompress_bounded(raw)?;
    let bundle: RawBundle<'_> =
        serde_json::from_slice(&bytes).map_err(|_| failure("指纹资源包格式无效"))?;
    validate(&bundle.revision)?;
    let metadata = metadata_from_bank_raw(
        &bundle.revision,
        bundle.bank.get(),
        compat(&bundle.algorithm, bundle.sdk.as_deref()),
        updated,
    )?;
    let tokenizer = need_tokenizer
        .then(|| tokenizer::Bank::from_json_str(bundle.tokenizer.get()))
        .transpose()?;
    let detector = STANDARD
        .decode(bundle.detector.as_bytes())
        .map_err(|_| failure("评分参数格式无效"))?;
    let detector = lmfpd::Detector::load_bytes(bundle.bank.get().as_bytes(), &detector)
        .map_err(|_| failure("指纹库与评分参数不匹配"))?;
    Ok(Resource {
        detector,
        tokenizer,
        metadata,
    })
}
#[cfg(test)]
fn load(raw: &[u8], updated: bool) -> Result<Resource> {
    load_with(raw, updated, true)
}
impl Service {
    pub(super) fn lm_builtin_resource_for(need_tokenizer: bool) -> Result<Arc<Resource>> {
        load_with(BUNDLE, false, need_tokenizer).map(Arc::new)
    }
    #[cfg(test)]
    pub(super) fn lm_resource(&self) -> Result<Arc<Resource>> {
        self.lm_resource_for(true)
    }
    pub(super) fn lm_resource_for(&self, need_tokenizer: bool) -> Result<Arc<Resource>> {
        let mut cached = self.0.lm.lock();
        if let Some(resource) = cached.as_ref() {
            if !need_tokenizer || resource.tokenizer.is_some() {
                return Ok(resource.clone());
            }
        }
        let dir = self.0.path.parent().unwrap();
        let resource = Arc::new(load_or_fallback(dir, need_tokenizer)?);
        *cached = Some(resource.clone());
        // Lock order: self.0.lm -> self.0.data; callers never hold data when locking lm.
        let status_changed = {
            let mut data = self.0.data.lock();
            let changed = data
                .lm_status
                .as_ref()
                .is_some_and(|prev| prev != &resource.metadata);
            data.lm_status = Some(resource.metadata.clone());
            changed
        };
        drop(cached);
        if status_changed {
            self.changed();
        }
        Ok(resource)
    }
    fn install_lm_bundle(&self, raw: Vec<u8>) -> Result<Option<Arc<Resource>>> {
        // What was downloaded is upstream's own files, each checked against
        // its tree. One this build cannot read is in a layout it does not
        // know, and the data in use stays.
        let resource = Arc::new(
            load_with(&raw, true, true)
                .map_err(|_| failure("上游指纹数据格式已变化，请升级应用"))?,
        );
        if superseded(&resource.metadata["version"]["built_at"]) {
            return Ok(None);
        }
        let cache = self.0.path.parent().unwrap().join(CACHE);
        storage::atomic_write_bounded(&cache, &raw, None, LIMIT)?;
        Ok(Some(resource))
    }
    /// Goes back to the bank built into this build: the downloaded one is
    /// deleted, and with it what the last update left to show. Jobs under
    /// way keep the bank they began with.
    pub fn restore_lm_bank(&self) -> Result<Value> {
        // Lock order: self.0.lm -> self.0.data, as a load and an update's
        // commit take them, so neither reads the cache or puts a resource
        // back between the file going and the state saying so. An update
        // under way would write its download after this, and is waited out.
        let mut lm = self.0.lm.lock();
        let mut data = self.0.data.lock();
        if data.lm_updating {
            return Err(failure("指纹库正在更新"));
        }
        // What the last update left to show is given up first. Were the
        // download deleted first and this then not saved, it would be gone
        // with the built-in bank shown as the one last checked and updated,
        // and nothing left to restore from.
        let mut next = data.saved.clone();
        next.lm_bank = SavedLmBank::default();
        self.save(&mut data, next)?;
        let cache = self.0.path.parent().unwrap().join(CACHE);
        let out = match std::fs::remove_file(&cache) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                // The download stays in use, and the restore can be asked again.
                Err(failure("指纹库缓存无法删除，请重试"))
            }
            _ => {
                *lm = None;
                data.lm_status = Some(builtin_metadata());
                data.lm_error = None;
                Ok(status(&mut data))
            }
        };
        drop(data);
        drop(lm);
        self.changed();
        out
    }
    pub async fn update_lm_bank(&self) -> Result<Value> {
        // The API is addressed by repository id, which outlives upstream renames
        // (Ikaleio/dubias, formerly Ikaleio/lm-detector); raw files have no such form.
        self.update_lm_bank_from(
            "https://api.github.com/repositories/1368475153",
            "https://raw.githubusercontent.com/Ikaleio/dubias",
        )
        .await
    }
    async fn update_lm_bank_from(&self, api: &str, raw_source: &str) -> Result<Value> {
        {
            let mut data = self.0.data.lock();
            if data.lm_updating {
                return Err(failure("指纹库正在更新"));
            }
            data.lm_updating = true;
            data.lm_error = None;
        }
        self.changed();
        let result = async {
            let service = self.clone();
            let (current, has_cache) = tokio::task::spawn_blocking(move || {
                // Validate the full bundle (including tokenizer) so a broken tokenizer
                // cache is evicted instead of short-circuiting as "up-to-date".
                let current = service.lm_resource_for(true).ok();
                // Check after load_or_fallback so an evicted incompatible, corrupt, or
                // superseded cache does not force re-downloading the bundled revision.
                let has_cache = service.0.path.parent().unwrap().join(CACHE).exists();
                (current, has_cache)
            })
            .await
            .map_err(|_| failure("指纹资源加载失败"))?;
            let revision = current
                .as_ref()
                .filter(|resource| resource.metadata["source"] == "cache" || !has_cache)
                .map(|resource| resource.version());
            let raw = download(
                revision.as_ref().and_then(|v| v["revision"].as_str()),
                api,
                raw_source,
            )
            .await?;
            let installed = match raw {
                Some(raw) => {
                    let service = self.clone();
                    tokio::task::spawn_blocking(move || service.install_lm_bundle(raw))
                        .await
                        .map_err(|_| failure("指纹资源加载失败"))??
                }
                None => None,
            };
            match installed {
                Some(resource) => Ok((resource, true)),
                None => current
                    .map(|resource| (resource, false))
                    .ok_or_else(|| failure("指纹资源不可用，请重试更新")),
            }
        }
        .await;
        let commit_svc = self.clone();
        let result = tokio::task::spawn_blocking(move || {
            // Lock order: self.0.lm -> self.0.data (same as lm_resource_for);
            // running jobs retain their own Arc<Resource>.
            let mut lm = commit_svc.0.lm.lock();
            let mut data = commit_svc.0.data.lock();
            data.lm_updating = false;
            let mut next = data.saved.clone();
            next.lm_bank.checked_at = Some(commit_svc.now());
            match result {
                Ok((resource, updated)) => {
                    data.lm_status = Some(resource.metadata.clone());
                    *lm = Some(resource);
                    next.lm_bank.error = None;
                    next.lm_bank.result =
                        Some(if updated { "updated" } else { "up-to-date" }.into());
                    if updated {
                        next.lm_bank.updated_at = next.lm_bank.checked_at;
                    }
                }
                Err(error) => {
                    data.lm_status = None;
                    next.lm_bank.result = Some("failed".into());
                    next.lm_bank.error = Some(error.message);
                }
            }
            let out = match commit_svc.save(&mut data, next) {
                Ok(()) => Ok(status(&mut data)),
                Err(_) => {
                    let error = failure("检测库更新状态无法保存，请重试");
                    data.lm_error = Some(error.message.clone());
                    Err(error)
                }
            };
            if !data.has_active_fingerprint() {
                *lm = None;
            }
            out
        })
        .await
        .map_err(|_| failure("检测库更新状态保存中断"))?;
        self.changed();
        result
    }
}
async fn read(client: &reqwest::Client, url: &str) -> Result<Vec<u8>> {
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|_| failure("指纹库更新连接失败"))?;
    let status = response.status();
    if status.is_redirection() {
        // Redirects are never followed: a moved upstream needs a build that knows its new address.
        return Err(failure("指纹库上游地址已迁移，请升级应用"));
    }
    if !status.is_success() {
        return Err(failure("指纹库更新被上游拒绝或限流"));
    }
    crate::download::body(&mut response, LIMIT, "指纹库下载中断", "指纹库文件过大")
        .await
        .map_err(failure)
}
async fn tree(client: &reqwest::Client, api: &str, revision: &str) -> Result<Value> {
    let tree: Value =
        serde_json::from_slice(&read(client, &format!("{api}/git/trees/{revision}")).await?)
            .map_err(|_| failure("指纹库目录无效"))?;
    if tree["truncated"] == true || !tree["tree"].is_array() {
        return Err(failure("指纹库目录不完整"));
    }
    Ok(tree)
}
/// Every file under a directory of upstream's, by its path from there and
/// its git blob id. A directory within it is one more request.
async fn files(client: &reqwest::Client, api: &str, root: &str) -> Result<Vec<(String, String)>> {
    let mut found = Vec::new();
    let mut pending = vec![(String::new(), root.to_owned())];
    while let Some((prefix, sha)) = pending.pop() {
        let tree = tree(client, api, &sha).await?;
        for entry in tree["tree"].as_array().into_iter().flatten() {
            let (Some(name), Some(sha)) = (entry["path"].as_str(), entry["sha"].as_str()) else {
                continue;
            };
            match entry["type"].as_str() {
                Some("blob") => found.push((format!("{prefix}{name}"), sha.to_owned())),
                Some("tree") => pending.push((format!("{prefix}{name}/"), sha.to_owned())),
                _ => {}
            }
        }
    }
    Ok(found)
}
/// The version a `Cargo.toml` gives its package, where it writes one out:
/// a package may as well take its workspace's.
fn package_version(manifest: &str) -> Option<String> {
    let manifest = manifest.parse::<toml_edit::DocumentMut>().ok()?;
    let version = manifest.get("package")?.get("version")?.as_str()?;
    ((1..=32).contains(&version.len())
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b)))
    .then(|| version.to_owned())
}
fn tree_entry<'a>(tree: &'a Value, path: &str, kind: &str) -> Result<&'a str> {
    tree["tree"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| entry["path"] == path && entry["type"] == kind)
        .and_then(|entry| entry["sha"].as_str())
        .ok_or_else(|| failure("指纹资源缺失"))
}
async fn download(
    current_revision: Option<&str>,
    api: &str,
    raw_source: &str,
) -> Result<Option<Vec<u8>>> {
    let client = crate::download::direct_client(10, Some(90), "vela fingerprint-bank")
        .map_err(|_| failure("无法创建指纹更新连接"))?;
    let commit: Value =
        serde_json::from_slice(&read(&client, &format!("{api}/commits/main")).await?)
            .map_err(|_| failure("指纹库提交无效"))?;
    let revision = compat::string(&commit["sha"]);
    if revision.len() != 40 || !revision.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(failure("指纹库提交无效"));
    }
    if current_revision == Some(revision) {
        return Ok(None);
    }
    // Resolve only the data and algorithm directories, never the full repository tree.
    let root = tree(&client, api, revision).await?;
    let (data, shared, sdk) = tokio::try_join!(
        tree(&client, api, tree_entry(&root, "data", "tree")?),
        tree(&client, api, tree_entry(&root, "shared", "tree")?),
        tree(&client, api, tree_entry(&root, "sdk", "tree")?),
    )?;
    let rust = tree(&client, api, tree_entry(&sdk, "rust", "tree")?).await?;
    // The files upstream scores this data with go into the bundle as they
    // are, whether or not they are the ones this build pins: what differs
    // is shown as such, and only data that cannot be read is refused.
    let algorithm: serde_json::Map<_, _> = files(&client, api, tree_entry(&rust, "src", "tree")?)
        .await?
        .into_iter()
        .map(|(path, sha)| (format!("sdk/rust/src/{path}"), sha))
        .chain(
            shared["tree"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|entry| entry["type"] == "blob")
                .filter_map(|entry| {
                    Some((
                        format!("shared/{}", entry["path"].as_str()?),
                        entry["sha"].as_str()?.to_owned(),
                    ))
                }),
        )
        .filter(|(path, _)| scored(path))
        .map(|(path, sha)| (path, json!(sha)))
        .collect();
    let mut files = HashMap::new();
    for (path, directory) in [
        ("data/unified_bank.json", &data),
        ("data/shared_detector.bin", &data),
        ("data/tokenizer_bank.json", &data),
        ("sdk/rust/Cargo.toml", &rust),
    ] {
        let expected = tree_entry(directory, path.rsplit('/').next().unwrap(), "blob")?;
        let raw = read(&client, &format!("{raw_source}/{revision}/{path}")).await?;
        if git_blob_digest(&raw) != expected {
            return Err(failure("指纹资源内容校验失败"));
        }
        files.insert(path, raw);
    }
    // Which SDK upstream's is its package says. Where that cannot be told
    // the data is none the worse: the bundle names no version, and is
    // marked as scored by an SDK that is not known to be this build's.
    let sdk = std::str::from_utf8(&files["sdk/rust/Cargo.toml"])
        .ok()
        .and_then(package_version);
    let original: Value = serde_json::from_slice(&files["data/unified_bank.json"])
        .map_err(|_| failure("指纹库格式无效"))?;
    let models = original["models"]
        .as_array()
        .ok_or_else(|| failure("指纹模型目录缺失"))?;
    if models.is_empty() || models.len() > 256 {
        return Err(failure("指纹模型目录无效"));
    }
    let models: Vec<_> = models
        .iter()
        .map(|m| {
            [
                "id",
                "display_name",
                "family",
                "family_name",
                "response_count",
            ]
            .into_iter()
            .map(|k| (k.to_owned(), m[k].clone()))
            .collect::<serde_json::Map<_, _>>()
        })
        .collect();
    let bundle = Bundle {
        revision: revision.into(),
        bank: json!({"built_at":original["built_at"],"models":models}),
        detector: STANDARD.encode(&files["data/shared_detector.bin"]),
        tokenizer: serde_json::from_slice(&files["data/tokenizer_bank.json"])
            .map_err(|_| failure("分词器库格式无效"))?,
        algorithm: algorithm.into(),
        sdk,
    };
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    gzip.write_all(&serde_json::to_vec(&bundle).map_err(|_| failure("指纹资源无法编码"))?)
        .map_err(|_| failure("指纹资源无法编码"))?;
    gzip.finish()
        .map(Some)
        .map_err(|_| failure("指纹资源无法编码"))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{
        add, automatic_downgrade_round, completed, enable_detection, fingerprint_request,
        fingerprint_response, fixture, lm_sample, protocol_response, response, server, ua,
    };
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// An SDK version of upstream's other than the one this build pins.
    const UPSTREAM_SDK: &str = "9.8.7";
    /// The files the update downloads, as upstream would serve a bundle's,
    /// its SDK of the version the bundle names: one that names none takes
    /// its version from a workspace, which the package alone does not tell.
    fn upstream_files(bundle: &Bundle) -> HashMap<String, Vec<u8>> {
        let version = match &bundle.sdk {
            Some(sdk) => format!("version = \"{sdk}\" # as released"),
            None => "version.workspace = true".to_owned(),
        };
        HashMap::from([
            (
                "data/unified_bank.json".to_owned(),
                serde_json::to_vec(&bundle.bank).unwrap(),
            ),
            (
                "data/shared_detector.bin".to_owned(),
                STANDARD.decode(&bundle.detector).unwrap(),
            ),
            (
                "data/tokenizer_bank.json".to_owned(),
                serde_json::to_vec(&bundle.tokenizer).unwrap(),
            ),
            (
                "sdk/rust/Cargo.toml".to_owned(),
                format!(
                    "[package]\nname = \"lmfpd\"\n{version}\n\n[dependencies]\nversion = \"0\"\n"
                )
                .into_bytes(),
            ),
        ])
    }
    /// Upstream's trees as the update asks for them, a directory a request:
    /// the downloaded files, and what `listing` names under `sdk/rust/src/`
    /// and `shared/`, where a directory of the SDK's is a tree of its own.
    fn upstream_trees(listing: &Value, files: &HashMap<String, Vec<u8>>) -> HashMap<String, Value> {
        let branch = |path: &str, sha: char| json!({"path":path,"sha":sha.to_string().repeat(40),"type":"tree"});
        let blob = |path: &str, sha: &Value| json!({"path":path,"sha":sha,"type":"blob"});
        let served = |path: &str| json!(git_blob_digest(&files[path]));
        let (mut src, mut shared) = (Vec::new(), Vec::new());
        let mut directories: HashMap<&str, Vec<Value>> = HashMap::new();
        for (path, sha) in listing.as_object().unwrap() {
            if let Some(name) = path.strip_prefix("shared/") {
                shared.push(blob(name, sha));
            } else if let Some(file) = path.strip_prefix("sdk/rust/src/") {
                match file.split_once('/') {
                    Some((directory, name)) => directories
                        .entry(directory)
                        .or_default()
                        .push(blob(name, sha)),
                    None => src.push(blob(file, sha)),
                }
            }
        }
        let mut trees = HashMap::new();
        for (directory, entries) in directories {
            let sha = git_blob_digest(directory.as_bytes());
            src.push(json!({"path":directory,"sha":sha,"type":"tree"}));
            trees.insert(sha, json!({"tree":entries}));
        }
        trees.extend([
            (
                "root".to_owned(),
                json!({"tree":[branch("data", 'd'), branch("sdk", 'e'), branch("shared", 'c')]}),
            ),
            (
                "d".repeat(40),
                json!({"tree":files.keys().filter_map(|path| Some(blob(path.strip_prefix("data/")?, &served(path)))).collect::<Vec<_>>()}),
            ),
            ("e".repeat(40), json!({"tree":[branch("rust", 'f')]})),
            (
                "f".repeat(40),
                json!({"tree":[branch("src", 'a'), blob("Cargo.toml", &served("sdk/rust/Cargo.toml"))]}),
            ),
            ("a".repeat(40), json!({"tree":src})),
            ("c".repeat(40), json!({"tree":shared})),
        ]);
        trees
    }
    /// The file a raw request names after its revision.
    fn raw_file<'a>(files: &'a HashMap<String, Vec<u8>>, path: &str) -> Option<&'a Vec<u8>> {
        files.get(path.trim_start_matches('/').split_once('/')?.1)
    }

    #[tokio::test]
    async fn update_status_survives_restart_and_same_revision_skips_resource_requests() {
        let bundle = unpack(BUNDLE).unwrap();
        let files = upstream_files(&bundle);
        let mut listing = bundle.algorithm.clone();
        // Transport and entry point changes are unrelated to offline scoring.
        for path in ["data.rs", "error.rs", "lib.rs", "request.rs", "sample.rs"] {
            listing[format!("sdk/rust/src/{path}")] = "changed-sdk-transport".into();
        }
        let trees = upstream_trees(&listing, &files);
        let mode = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let state = mode.clone();
        let hits = requests.clone();
        let pinned_revision = bundle.revision.clone();
        let port = server(move |request| {
            let path = request.uri().path().to_owned();
            hits.lock().push(request.uri().to_string());
            let mode = state.load(Ordering::SeqCst);
            let reply = if mode == 2 {
                response(503, "text/plain", "fixture unavailable")
            } else if path == "/commits/main" {
                response(200, "application/json", json!({"sha":if mode == 0 { pinned_revision.clone() } else if mode >= 3 { "2".repeat(40) } else { "1".repeat(40) }}).to_string())
            } else if let Some(sha) = path.strip_prefix("/git/trees/") {
                let mut tree = trees.get(sha).unwrap_or(&trees["root"]).clone();
                if mode == 4 && sha == "a".repeat(40) {
                    let changed = tree["tree"].as_array_mut().unwrap().iter_mut().find(|entry| entry["path"] == "analysis.rs").unwrap();
                    changed["sha"] = json!("changed-scoring");
                }
                if mode == 5 { tree["truncated"] = true.into(); }
                response(200, "application/json", tree.to_string())
            } else if let Some(file) = raw_file(&files, &path) {
                if mode == 3 && path.contains("/data/") {
                    response(200, "application/octet-stream", "corrupt fixture")
                } else {
                    response(200, "application/octet-stream", file.clone())
                }
            } else {
                response(404, "text/plain", "unknown fixture path")
            };
            async move { reply }
        }).await;
        let source = format!("http://127.0.0.1:{port}");
        let (dir, service) = fixture();
        let original = service.lm_resource().unwrap();
        let first = service.update_lm_bank_from(&source, &source).await.unwrap();
        assert_eq!(first["result"], "up-to-date");
        assert_eq!(first["checkedAt"], service.now());
        assert!(first["updatedAt"].is_null());
        assert_eq!(*requests.lock(), vec!["/commits/main"]);
        assert!(!dir.path().join(CACHE).exists());
        let restarted = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut restarted.0.data.lock()), first);

        mode.store(1, Ordering::SeqCst);
        service.0.clock.fetch_add(1000, Ordering::SeqCst);
        let updated = service.update_lm_bank_from(&source, &source).await.unwrap();
        assert_eq!(updated["result"], "updated");
        assert!(requests
            .lock()
            .iter()
            .all(|path| !path.contains("recursive")));
        assert_eq!(
            requests
                .lock()
                .iter()
                .filter(|path| path.contains("/data/"))
                .count(),
            3
        );
        assert_eq!(updated["version"]["revision"], "1".repeat(40));
        assert_eq!(updated["compat"]["exact"], true);
        assert_eq!(updated["updatedAt"], service.now());
        assert_eq!(original.version()["revision"], bundle.revision);
        let saved = std::fs::read(dir.path().join(CACHE)).unwrap();
        let restarted = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut restarted.0.data.lock()), updated);

        requests.lock().clear();
        service.0.clock.fetch_add(1000, Ordering::SeqCst);
        let unchanged = service.update_lm_bank_from(&source, &source).await.unwrap();
        assert_eq!(unchanged["result"], "up-to-date");
        assert_eq!(unchanged["updatedAt"], updated["updatedAt"]);
        assert_eq!(*requests.lock(), vec!["/commits/main"]);
        for failure_mode in [2, 3, 5] {
            mode.store(failure_mode, Ordering::SeqCst);
            service.0.clock.fetch_add(1000, Ordering::SeqCst);
            let failed = service.update_lm_bank_from(&source, &source).await.unwrap();
            assert_eq!(failed["result"], "failed");
            assert_eq!(failed["checkedAt"], service.now());
            assert_eq!(failed["updatedAt"], updated["updatedAt"]);
            assert!(failed["error"].is_string());
            assert_eq!(std::fs::read(dir.path().join(CACHE)).unwrap(), saved);
            let restarted = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
            assert_eq!(status(&mut restarted.0.data.lock()), failed);
        }
        // Upstream scoring by another file is no failure: its data is read
        // all the same, and says so until this build pins that file too.
        mode.store(4, Ordering::SeqCst);
        service.0.clock.fetch_add(1000, Ordering::SeqCst);
        let compatible = service.update_lm_bank_from(&source, &source).await.unwrap();
        assert_eq!(compatible["result"], "updated");
        assert_eq!(compatible["version"]["revision"], "2".repeat(40));
        let pinned: Value = serde_json::from_str(MANIFEST).unwrap();
        assert_eq!(
            compatible["compat"],
            json!({"exact":false,"sdk":pinned["sdk"],"upstreamSdk":pinned["sdk"]})
        );
        let restarted = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut restarted.0.data.lock()), compatible);

        // An unusable local bundle is dropped without a copy, so the built-in
        // one is what a matching revision is compared with.
        std::fs::write(dir.path().join(CACHE), b"corrupt fixture").unwrap();
        let repaired = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(
            repaired.lm_resource().unwrap().metadata["source"],
            "builtin"
        );
        assert!(std::fs::read_dir(dir.path()).unwrap().all(|entry| !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(CACHE)));
        mode.store(0, Ordering::SeqCst);
        requests.lock().clear();
        let repair_same_rev = repaired
            .update_lm_bank_from(&source, &source)
            .await
            .unwrap();
        assert_eq!(repair_same_rev["result"], "up-to-date");
        assert_eq!(*requests.lock(), vec!["/commits/main"]);
        assert_eq!(
            repaired.lm_resource().unwrap().metadata["source"],
            "builtin"
        );

        std::fs::write(dir.path().join(CACHE), b"corrupt fixture").unwrap();
        let repaired = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        mode.store(1, Ordering::SeqCst);
        requests.lock().clear();
        let repair = repaired
            .update_lm_bank_from(&source, &source)
            .await
            .unwrap();
        assert_eq!(repair["result"], "updated");
        assert!(repair["error"].is_null());
        assert!(requests.lock().len() > 1);
        assert_eq!(
            repaired.lm_resource().unwrap().version()["revision"],
            "1".repeat(40)
        );

        // State write conflicts remain errors; never claim that check metadata was saved.
        let mut external = std::fs::read(&repaired.0.path).unwrap();
        external.push(b' ');
        std::fs::write(&repaired.0.path, &external).unwrap();
        assert!(repaired
            .update_lm_bank_from(&source, &source)
            .await
            .is_err());
        assert_eq!(std::fs::read(&repaired.0.path).unwrap(), external);
        let failed = status(&mut repaired.0.data.lock());
        assert_eq!(failed["updating"], false);
        assert_eq!(failed["checkedAt"], repair["checkedAt"]);
        assert_eq!(failed["error"], "检测库更新状态无法保存，请重试");
    }

    #[tokio::test]
    async fn simultaneous_updates_are_rejected_without_changing_check_time() {
        let started = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let entered = started.clone();
        let wait = release.clone();
        let revision = unpack(BUNDLE).unwrap().revision;
        let port = server(move |_| {
            let entered = entered.clone();
            let wait = wait.clone();
            let revision = revision.clone();
            async move {
                entered.notify_one();
                wait.notified().await;
                response(200, "application/json", json!({"sha":revision}).to_string())
            }
        })
        .await;
        let source = format!("http://127.0.0.1:{port}");
        let (_dir, service) = fixture();
        let running = service.clone();
        let url = source.clone();
        let task = tokio::spawn(async move { running.update_lm_bank_from(&url, &url).await });
        tokio::time::timeout(std::time::Duration::from_secs(10), started.notified())
            .await
            .unwrap();
        assert!(service.update_lm_bank_from(&source, &source).await.is_err());
        assert!(status(&mut service.0.data.lock())["checkedAt"].is_null());
        assert_eq!(status(&mut service.0.data.lock())["updating"], true);
        release.notify_one();
        assert_eq!(task.await.unwrap().unwrap()["result"], "up-to-date");
        assert_eq!(status(&mut service.0.data.lock())["updating"], false);
    }

    #[tokio::test]
    async fn moved_upstream_is_reported_apart_from_refusal_and_never_followed() {
        let revision = unpack(BUNDLE).unwrap().revision;
        for (code, message) in [
            (301, "指纹库上游地址已迁移，请升级应用"),
            (302, "指纹库上游地址已迁移，请升级应用"),
            (403, "指纹库更新被上游拒绝或限流"),
            (503, "指纹库更新被上游拒绝或限流"),
        ] {
            let requests = Arc::new(Mutex::new(Vec::new()));
            let hits = requests.clone();
            let revision = revision.clone();
            let port = server(move |request| {
                let path = request.uri().path().to_owned();
                hits.lock().push(path.clone());
                // Following the redirect would reach a valid, already current revision.
                let reply = if path == "/commits/main" {
                    let mut reply = response(code, "text/plain", "fixture status");
                    reply
                        .headers_mut()
                        .insert("location", "/moved/commits/main".parse().unwrap());
                    reply
                } else {
                    response(
                        200,
                        "application/json",
                        json!({"sha": revision}).to_string(),
                    )
                };
                async move { reply }
            })
            .await;
            let source = format!("http://127.0.0.1:{port}");
            let (dir, service) = fixture();
            let failed = service.update_lm_bank_from(&source, &source).await.unwrap();
            assert_eq!(failed["result"], "failed", "{code}");
            assert_eq!(failed["error"], message, "{code}");
            assert_eq!(*requests.lock(), vec!["/commits/main"], "{code}");
            assert!(!dir.path().join(CACHE).exists());
        }
    }

    #[test]
    fn streamed_metadata_matches_loader_and_rejects_incomplete_or_oversize_bundles() {
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        assert_eq!(manifest["sha256"], crate::storage::digest(BUNDLE));
        let bundle = unpack(BUNDLE).unwrap();
        assert_eq!(builtin_metadata(), metadata(&bundle, false));
        for updated in [false, true] {
            assert_eq!(
                unpack_metadata(BUNDLE, updated).unwrap(),
                metadata(&bundle, updated)
            );
        }
        let mut corrupt = BUNDLE.to_vec();
        let end = corrupt.len() - 5;
        corrupt[end] ^= 1;
        assert!(unpack_metadata(&corrupt, false).is_err());
        assert!(unpack_metadata(&BUNDLE[..BUNDLE.len() - 8], false).is_err());
        // Which files scored the data is told, not judged; a bundle that
        // names no commit is not one.
        let mut other = unpack(BUNDLE).unwrap();
        other.algorithm = json!({});
        assert_eq!(
            unpack_metadata(&pack(&other), true).unwrap(),
            metadata(&other, true)
        );
        assert_eq!(metadata(&other, true)["compat"]["exact"], false);
        other.revision = "main".into();
        assert!(unpack_metadata(&pack(&other), true).is_err());
        let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
        gzip.write_all(&serde_json::to_vec(&bundle).unwrap())
            .unwrap();
        std::io::copy(&mut std::io::repeat(b' ').take(LIMIT), &mut gzip).unwrap();
        let oversized = gzip.finish().unwrap();
        assert_eq!(
            unpack_metadata(&oversized, false).unwrap_err().message,
            "指纹资源包过大"
        );
    }
    #[test]
    fn the_vendored_sdk_is_the_one_the_manifest_pins() {
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        let pinned = manifest["algorithm"].as_object().unwrap();
        let vendor = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/lmfpd");
        // Every file of the SDK that scores is upstream's, byte for byte,
        // and the manifest names each of them and nothing else of the SDK.
        let mut vendored = serde_json::Map::new();
        let mut directories = vec![vendor.join("src")];
        while let Some(directory) = directories.pop() {
            for entry in std::fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    directories.push(path);
                    continue;
                }
                let file = path.strip_prefix(vendor.join("src")).unwrap();
                let file: Vec<_> = file.iter().map(|part| part.to_string_lossy()).collect();
                let upstream = format!("sdk/rust/src/{}", file.join("/"));
                if scored(&upstream) {
                    let id = git_blob_digest(&std::fs::read(&path).unwrap());
                    vendored.insert(upstream, id.into());
                }
            }
        }
        let sdk: serde_json::Map<_, _> = pinned
            .iter()
            .filter(|(path, _)| path.starts_with("sdk/"))
            .map(|(path, id)| (path.clone(), id.clone()))
            .collect();
        assert_eq!(vendored, sdk);
        assert!(pinned.keys().all(|path| scored(path)));
        // The package says of itself which SDK it is, as the manifest does.
        let package = std::fs::read_to_string(vendor.join("Cargo.toml")).unwrap();
        assert_eq!(manifest["sdk"], json!(package_version(&package).unwrap()));
        // The built-in bank is of the revision its manifest names, scored
        // upstream by the files pinned here, of the same SDK.
        let bundle = unpack(BUNDLE).unwrap();
        assert_eq!(json!(bundle.revision), manifest["revision"]);
        assert_eq!(bundle.algorithm, manifest["algorithm"]);
        assert_eq!(json!(bundle.sdk), manifest["sdk"]);
    }
    #[test]
    fn pinned_sdk_matches_upstream_scoring_fixtures() {
        let resource = load(BUNDLE, false).unwrap();
        let fixture: Value =
            serde_json::from_str(include_str!("fixtures/lm-analyze.json")).unwrap();
        assert_eq!(resource.version()["built_at"], fixture["data"]["built_at"]);
        let cases = fixture["cases"].as_array().unwrap();
        assert!(
            cases.iter().any(|c| c["name"] == "strict-overlong"),
            "missing strict-overlong conformance case"
        );
        for case in cases {
            let outputs: Vec<lmfpd::Output> =
                serde_json::from_value(case["outputs"].clone()).unwrap();
            let actual = serde_json::to_value(
                resource
                    .detector
                    .analyze(&outputs, case["strict"] == true)
                    .unwrap(),
            )
            .unwrap();
            let expected = &case["expected"];
            for key in [
                "decision",
                "prediction",
                "family_prediction",
                "used_outputs",
                "probability_status",
                "diagnostics",
            ] {
                assert_eq!(actual[key], expected[key], "{} / {key}", case["name"]);
            }
            for metric in ["probability", "ranking_score"] {
                match (actual[metric].as_f64(), expected[metric].as_f64()) {
                    (Some(a), Some(b)) => {
                        assert!(
                            (a - b).abs() < 1e-9,
                            "{} / {metric}: {a} vs {b}",
                            case["name"]
                        )
                    }
                    (None, None) => (),
                    _ => panic!("{} / {metric} mismatch", case["name"]),
                }
            }
            let actual_results = actual["results"].as_array().unwrap();
            let expected_results = expected["results"].as_array().unwrap();
            assert_eq!(
                actual_results.len(),
                expected_results.len(),
                "{} / results len",
                case["name"]
            );
            for (a, b) in actual_results.iter().zip(expected_results) {
                assert_eq!(a["model"], b["model"]);
                assert!(
                    (a["score"].as_f64().unwrap() - b["score"].as_f64().unwrap()).abs() < 1e-9,
                    "{} / {}: actual {}, expected {}",
                    case["name"],
                    a["model"],
                    a["score"],
                    b["score"]
                );
            }
            if case["name"] == "strict-overlong" {
                let relaxed = resource.detector.analyze(&outputs, false).unwrap();
                assert_eq!(relaxed.prediction, expected["prediction"].as_str().unwrap());
                assert!(
                    (relaxed.ranking_score.unwrap() - expected["ranking_score"].as_f64().unwrap())
                        .abs()
                        < 1e-9
                );
                assert!(actual["diagnostics"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .zip(&outputs)
                    .all(|(d, o)| d["parsed_numbers"].as_u64().unwrap() > o.expected_count));
                assert!(relaxed
                    .diagnostics
                    .iter()
                    .zip(&outputs)
                    .all(|(d, o)| d.parsed_numbers as u64 == o.expected_count));
            }
        }
    }
    #[test]
    fn bundled_bank_holds_the_models_its_manifest_lists_and_keeps_a_cache_scored_by_other_files() {
        let resource = load(BUNDLE, false).unwrap();
        // What the manifest lists is what the panel shows before the bank
        // is read: the same models, named alike and in the same order. One
        // that stands for several is no model a downgrade can be named by.
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        let listed: Vec<_> = manifest["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| (m["id"].as_str().unwrap(), m["name"].as_str().unwrap()))
            .collect();
        let held: Vec<_> = resource
            .detector
            .models()
            .iter()
            .map(|m| (m.id.as_str(), m.display_name.as_str()))
            .collect();
        assert!(!listed.is_empty());
        assert_eq!(held, listed);
        for (id, name) in listed {
            if !name.contains('/') {
                assert!(
                    downgrade::lm_contains(&resource.detector, id),
                    "missing bundled model {id}"
                );
            }
        }

        // A cache whose data was scored upstream by other files than this
        // build's is read like any other and marked, as is one from a
        // release that listed its own files and no SDK version.
        for (changed, previous) in [
            (
                "sdk/rust/src/challenge.rs",
                "e6430c11899532acf55c2fd7a95f2d0d3befe51d",
            ),
            (
                "sdk/rust/src/rerank/kernel.rs",
                "d33e19614172f4c683908ebd7bc7a721b6e6a48d",
            ),
        ] {
            let (dir, service) = fixture();
            let mut other = unpack(BUNDLE).unwrap();
            other.revision = "59ce13d1d206f29d980a9c2f8e494d7dee36402a".into();
            other.algorithm[changed] = previous.into();
            other.sdk = None;
            std::fs::write(dir.path().join(CACHE), pack(&other)).unwrap();
            let status = initial_status(dir.path());
            assert_eq!(status["source"], "cache");
            assert_eq!(status["version"]["revision"], other.revision);
            assert_eq!(status["compat"]["exact"], false);
            assert!(status["compat"]["upstreamSdk"].is_null());
            let loaded = service.lm_resource().unwrap();
            assert_eq!(loaded.metadata, status);
            assert!(dir.path().join(CACHE).exists());
            let report = loaded
                .analyze(&[lmfpd::Output {
                    text: lm_sample(0),
                    expected_count: 300,
                }])
                .unwrap();
            assert_eq!(report["bank_version"]["compat"], status["compat"]);
            assert!(!scored_as_upstream(&report));
        }
        let builtin = load(BUNDLE, false).unwrap();
        assert_eq!(builtin.metadata["compat"]["exact"], true);
        assert!(scored_as_upstream(
            &builtin
                .analyze(&[lmfpd::Output {
                    text: lm_sample(0),
                    expected_count: 300,
                }])
                .unwrap()
        ));
        // A report from before any of this says nothing and stands as it was.
        assert!(scored_as_upstream(
            &json!({"bank_version":{"revision":"fixture"}})
        ));
    }
    #[tokio::test]
    async fn update_from_a_cold_start_keeps_a_readable_cache_and_drops_an_unreadable_one() {
        let mut old = unpack(BUNDLE).unwrap();
        let pinned_revision = old.revision.clone();
        old.revision = "33fb43f26670be0ed7817ab13e5c4c4731ccb76a".into();
        old.algorithm["sdk/rust/src/analysis.rs"] =
            "02d6c14f9529a747c2e8d40a724873168a75a2f5".into();
        let stale_bytes = pack(&old);

        let requests = Arc::new(Mutex::new(Vec::new()));
        let hits = requests.clone();
        let rev = old.revision.clone();
        let port = server(move |request| {
            let path = request.uri().path().to_owned();
            hits.lock().push(request.uri().to_string());
            let rev = rev.clone();
            async move {
                if path == "/commits/main" {
                    response(200, "application/json", json!({"sha": rev}).to_string())
                } else {
                    response(500, "text/plain", "unexpected redundant download")
                }
            }
        })
        .await;
        let source = format!("http://127.0.0.1:{port}");
        let (dir, service) = fixture();
        // Cold start directly into update_lm_bank_from with a cache on disk whose data
        // other files scored upstream (no prior initial_status or lm_resource call): it
        // is what upstream still serves, and stays.
        std::fs::write(dir.path().join(CACHE), &stale_bytes).unwrap();
        let cold = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        let updated = cold.update_lm_bank_from(&source, &source).await.unwrap();
        assert_eq!(updated["result"], "up-to-date");
        assert_eq!(updated["source"], "cache");
        assert_eq!(updated["version"]["revision"], old.revision);
        assert_eq!(updated["compat"]["exact"], false);
        assert!(updated["error"].is_null());
        assert_eq!(*requests.lock(), vec!["/commits/main"]);
        assert_eq!(std::fs::read(dir.path().join(CACHE)).unwrap(), stale_bytes);

        // Also confirm a cache with valid metadata but unreadable detector bytes
        // updates lm_status back to builtin even when the remote check fails.
        let mut bad_detector = unpack(BUNDLE).unwrap();
        bad_detector.revision = "64d4227000000000000000000000000000000000".into();
        bad_detector.detector = "not-valid-base64!!!".into();
        std::fs::write(dir.path().join(CACHE), pack(&bad_detector)).unwrap();
        let bad_port = server(|_| async { response(503, "text/plain", "offline") }).await;
        let bad_source = format!("http://127.0.0.1:{bad_port}");
        let stale_ui = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut stale_ui.0.data.lock())["source"], "cache");
        let failed = stale_ui
            .update_lm_bank_from(&bad_source, &bad_source)
            .await
            .unwrap();
        assert_eq!(failed["result"], "failed");
        assert_eq!(failed["source"], "builtin");
        assert_eq!(failed["version"]["revision"], pinned_revision);
        assert!(!dir.path().join(CACHE).exists());
    }
    fn retime_bundle(built_at: &str, revision: &str) -> Vec<u8> {
        let mut bundle = unpack(BUNDLE).unwrap();
        bundle.revision = revision.into();
        bundle.bank["built_at"] = built_at.into();
        edit_header(&mut bundle, |header| {
            header["bank_built_at"] = built_at.into()
        });
        pack(&bundle)
    }
    /// When the built-in bank was built, moved by some milliseconds and
    /// written as a clock eight hours east of UTC reads it.
    fn built_in_moved(milliseconds: i64) -> String {
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        let built = manifest["built_at"].as_str().unwrap();
        (chrono::DateTime::parse_from_rfc3339(built).unwrap()
            + chrono::Duration::milliseconds(milliseconds))
        .with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, false)
    }
    /// Rewrites the JSON header a detector file begins with.
    fn edit_header(bundle: &mut Bundle, edit: impl FnOnce(&mut Value)) {
        let raw_detector = STANDARD.decode(&bundle.detector).unwrap();
        let header_len = u32::from_le_bytes(raw_detector[..4].try_into().unwrap()) as usize;
        let mut header: Value = serde_json::from_slice(&raw_detector[4..4 + header_len]).unwrap();
        edit(&mut header);
        let planes_start = (4 + header_len).div_ceil(4) * 4;
        let new_header = serde_json::to_vec(&header).unwrap();
        let mut rebuilt = Vec::new();
        rebuilt.extend_from_slice(&(new_header.len() as u32).to_le_bytes());
        rebuilt.extend_from_slice(&new_header);
        while rebuilt.len() % 4 != 0 {
            rebuilt.push(0);
        }
        rebuilt.extend_from_slice(&raw_detector[planes_start..]);
        bundle.detector = STANDARD.encode(&rebuilt);
    }
    #[test]
    fn bundled_bank_replaces_older_compatible_cache_and_keeps_newer_cache() {
        let older_rev = "64d4227000000000000000000000000000000000";
        let older = retime_bundle("2026-11-30T20:33:39.651864+00:00", older_rev);
        // Confirm the synthetic older cache is structurally and algorithmically valid on its own.
        assert_eq!(load(&older, true).unwrap().version()["revision"], older_rev);

        let (dir, service) = fixture();
        std::fs::write(dir.path().join(CACHE), &older).unwrap();
        let status = initial_status(dir.path());
        assert_eq!(status["source"], "builtin");
        assert_eq!(
            status["version"]["revision"],
            unpack(BUNDLE).unwrap().revision
        );
        assert!(!dir.path().join(CACHE).exists());

        std::fs::write(dir.path().join(CACHE), &older).unwrap();
        let loaded = service.lm_resource().unwrap();
        assert_eq!(loaded.metadata["source"], "builtin");
        assert!(!dir.path().join(CACHE).exists());

        let newer_rev = "7777777000000000000000000000000000000000";
        let newer = retime_bundle("2099-01-01T00:00:00Z", newer_rev);
        let (dir, service) = fixture();
        std::fs::write(dir.path().join(CACHE), &newer).unwrap();
        let status = initial_status(dir.path());
        assert_eq!(status["source"], "cache");
        assert_eq!(status["version"]["revision"], newer_rev);
        assert!(dir.path().join(CACHE).exists());
        let loaded = service.lm_resource().unwrap();
        assert_eq!(loaded.metadata["source"], "cache");
        assert_eq!(loaded.version()["revision"], newer_rev);
    }
    fn pack(bundle: &Bundle) -> Vec<u8> {
        let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
        gzip.write_all(&serde_json::to_vec(bundle).unwrap())
            .unwrap();
        gzip.finish().unwrap()
    }
    #[test]
    fn unreadable_or_corrupt_update_keeps_current_bundle() {
        let (dir, service) = super::super::tests::fixture();
        let current = service.lm_resource().unwrap();
        service.install_lm_bundle(BUNDLE.to_vec()).unwrap();
        let original = std::fs::read(dir.path().join(CACHE)).unwrap();
        let mut invalid = unpack(BUNDLE).unwrap();
        invalid.bank["built_at"] = "invalid".into();
        assert!(service.install_lm_bundle(pack(&invalid)).is_err());
        // Data in a layout this build does not know asks for a newer build.
        let mut relaid = unpack(BUNDLE).unwrap();
        edit_header(&mut relaid, |header| {
            header["schema"] = "shared-detector-v3".into()
        });
        assert_eq!(
            service
                .install_lm_bundle(pack(&relaid))
                .err()
                .unwrap()
                .message,
            "上游指纹数据格式已变化，请升级应用"
        );
        let mut corrupt = BUNDLE.to_vec();
        corrupt[100] ^= 1;
        assert!(service.install_lm_bundle(corrupt).is_err());
        let mut mismatched = unpack(BUNDLE).unwrap();
        mismatched.tokenizer["classes"][0]["counts"] = json!([]);
        assert!(service.install_lm_bundle(pack(&mismatched)).is_err());
        assert_eq!(std::fs::read(dir.path().join(CACHE)).unwrap(), original);
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        assert_eq!(current.version()["revision"], manifest["revision"]);
        // Readable data is installed whichever files scored it upstream.
        let mut other = unpack(BUNDLE).unwrap();
        other.algorithm = json!({});
        let installed = service.install_lm_bundle(pack(&other)).unwrap().unwrap();
        assert_eq!(installed.metadata["compat"]["exact"], false);
        assert_eq!(std::fs::read(dir.path().join(CACHE)).unwrap(), pack(&other));
    }
    #[test]
    fn a_cache_from_before_sdk_versions_were_kept_is_read_and_not_taken_for_upstreams_scoring() {
        let (dir, service) = fixture();
        // Such a cache lists the files of the build that wrote it, its entry
        // point, loader and transport among them, and names no SDK version.
        let mut legacy = unpack(BUNDLE).unwrap();
        legacy.revision = "567e11d65a48d4fbba2713cc4dfbe685cdd05a73".into();
        legacy.sdk = None;
        legacy.algorithm["sdk/rust/src/lib.rs"] = "old-sdk-entry".into();
        legacy.algorithm["sdk/rust/src/request.rs"] = "old-sdk-transport".into();
        legacy.algorithm["sdk/rust/src/data.rs"] = "old-loader".into();
        std::fs::write(dir.path().join(CACHE), pack(&legacy)).unwrap();
        assert_eq!(
            service.lm_resource().unwrap().version()["revision"],
            legacy.revision
        );
        // Its scoring files are the pinned ones, of an SDK nothing tells.
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        let status = initial_status(dir.path());
        assert_eq!(status["source"], "cache");
        assert_eq!(
            status["compat"],
            json!({"exact":false,"sdk":manifest["sdk"],"upstreamSdk":null})
        );
        assert!(status["error"].is_null());
    }
    #[tokio::test]
    async fn only_the_pinned_files_of_the_pinned_sdk_score_as_upstream_did() {
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        let pinned = &manifest["sdk"];
        let agreed = json!({"exact":true,"sdk":pinned,"upstreamSdk":pinned});
        let scored_by = |bundle: &Bundle| {
            let resource = load(&pack(bundle), true).unwrap();
            let report = resource
                .analyze(&[lmfpd::Output {
                    text: lm_sample(0),
                    expected_count: 300,
                }])
                .unwrap();
            assert_eq!(
                report["bank_version"]["compat"],
                resource.metadata["compat"]
            );
            (
                resource.metadata["compat"].clone(),
                scored_as_upstream(&report),
            )
        };
        // The pinned files of the pinned SDK, as the built-in bank's are.
        let mut bundle = unpack(BUNDLE).unwrap();
        assert_eq!(scored_by(&bundle), (agreed.clone(), true));
        assert_eq!(builtin_metadata()["compat"], agreed);
        // The same files of another SDK: what changed is in a file no id is
        // pinned of, the entry point or the loader.
        bundle.sdk = Some(UPSTREAM_SDK.into());
        assert_eq!(
            scored_by(&bundle),
            (
                json!({"exact":false,"sdk":pinned,"upstreamSdk":UPSTREAM_SDK}),
                false
            )
        );
        // The same files of an SDK the bundle does not name.
        bundle.sdk = None;
        assert_eq!(
            scored_by(&bundle),
            (
                json!({"exact":false,"sdk":pinned,"upstreamSdk":null}),
                false
            )
        );
        // Another file of the pinned SDK version.
        bundle.sdk = unpack(BUNDLE).unwrap().sdk;
        bundle.algorithm["sdk/rust/src/analysis.rs"] = "changed-scoring".into();
        assert_eq!(
            scored_by(&bundle),
            (
                json!({"exact":false,"sdk":pinned,"upstreamSdk":pinned}),
                false
            )
        );

        // An update from an upstream whose SDK version alone moved on is
        // installed, and says which version that is.
        let newer_rev = "7777777000000000000000000000000000000000";
        let mut newer = unpack(&retime_bundle("2099-01-01T00:00:00Z", newer_rev)).unwrap();
        newer.sdk = Some(UPSTREAM_SDK.into());
        let (source, _) = mock_upstream(newer).await;
        let (dir, service) = fixture();
        let updated = service.update_lm_bank_from(&source, &source).await.unwrap();
        assert_eq!(updated["result"], "updated");
        assert_eq!(updated["version"]["revision"], newer_rev);
        assert_eq!(
            updated["compat"],
            json!({"exact":false,"sdk":pinned,"upstreamSdk":UPSTREAM_SDK})
        );
        let restarted = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut restarted.0.data.lock()), updated);
    }
    /// An upstream serving a bundle's data, scored there by the files the
    /// bundle lists.
    async fn mock_upstream(bundle: Bundle) -> (String, Arc<Mutex<Vec<String>>>) {
        mock_upstream_held(bundle, None).await
    }
    /// The same, which with `hold` says when it is asked for its commit and
    /// answers once told to.
    async fn mock_upstream_held(
        bundle: Bundle,
        hold: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let files = upstream_files(&bundle);
        let trees = upstream_trees(&bundle.algorithm, &files);
        let revision = bundle.revision;
        let requests = Arc::new(Mutex::new(Vec::new()));
        let hits = requests.clone();
        let port = server(move |request| {
            let path = request.uri().path().to_owned();
            hits.lock().push(request.uri().to_string());
            let reply = if path == "/commits/main" {
                response(
                    200,
                    "application/json",
                    json!({"sha": revision}).to_string(),
                )
            } else if let Some(sha) = path.strip_prefix("/git/trees/") {
                let tree = trees.get(sha).unwrap_or(&trees["root"]);
                response(200, "application/json", tree.to_string())
            } else if let Some(file) = raw_file(&files, &path) {
                response(200, "application/octet-stream", file.clone())
            } else {
                response(404, "text/plain", "unknown fixture path")
            };
            let hold = hold.clone().filter(|_| path == "/commits/main");
            async move {
                if let Some((asked, answer)) = hold {
                    asked.notify_one();
                    answer.notified().await;
                }
                reply
            }
        })
        .await;
        (format!("http://127.0.0.1:{port}"), requests)
    }
    #[tokio::test]
    async fn restoring_the_built_in_bank_leaves_running_jobs_theirs_and_waits_out_an_update() {
        let pinned = unpack(BUNDLE).unwrap().revision;
        let newer_rev = "7777777000000000000000000000000000000000";
        let newer = retime_bundle("2099-01-01T00:00:00Z", newer_rev);
        let (source, _) = mock_upstream(unpack(&newer).unwrap()).await;
        let notify = || Arc::new(tokio::sync::Notify::new());
        let (asked, answer) = (notify(), notify());
        let (asked_srv, answer_srv) = (asked.clone(), answer.clone());
        let hits = Arc::new(AtomicUsize::new(0));
        let port = server(move |_| {
            let (asked, answer) = (asked_srv.clone(), answer_srv.clone());
            let first = hits.fetch_add(1, Ordering::SeqCst) == 0;
            async move {
                if first {
                    asked.notify_one();
                    answer.notified().await;
                }
                fingerprint_response(&lm_sample(0))
            }
        })
        .await;
        let (dir, service) = fixture();
        let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
        ua(&service, ClientId::Codex);
        let updated = service.update_lm_bank_from(&source, &source).await.unwrap();
        assert_eq!(updated["source"], "cache");
        assert_eq!(updated["result"], "updated");

        // A job under way holds the downloaded bank and ends on it.
        let running = service
            .start(fingerprint_request(&service, &id, 1))
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(10), asked.notified())
            .await
            .unwrap();
        let restored = service.restore_lm_bank().unwrap();
        assert_eq!(restored["source"], "builtin");
        assert_eq!(restored["version"]["revision"], pinned);
        assert_eq!(restored["compat"]["exact"], true);
        for key in ["checkedAt", "updatedAt", "result", "error"] {
            assert!(restored[key].is_null(), "{key}");
        }
        assert!(!dir.path().join(CACHE).exists());
        assert_eq!(
            service.0.data.lock().contexts[&running.id]
                .lm
                .as_ref()
                .unwrap()
                .version()["revision"],
            newer_rev
        );
        answer.notify_one();
        let done = completed(&service, &running.id).await;
        assert_eq!(done.job.status, "completed");
        assert_eq!(
            done.job.report.unwrap()["bank_version"]["revision"],
            newer_rev
        );
        // The next job runs on the built-in bank, and a restart shows it.
        let next = service
            .start(fingerprint_request(&service, &id, 1))
            .unwrap();
        assert_eq!(next.resource_version["revision"], pinned);
        assert_eq!(
            completed(&service, &next.id).await.job.report.unwrap()["bank_version"]["revision"],
            pinned
        );
        let restarted = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut restarted.0.data.lock()), restored);
        assert_eq!(
            restarted.lm_resource().unwrap().metadata["source"],
            "builtin"
        );

        // An update under way would write its download after a restore, so
        // the restore is refused until the update has ended.
        let (asked, answer) = (notify(), notify());
        let (held, _) = mock_upstream_held(
            unpack(&newer).unwrap(),
            Some((asked.clone(), answer.clone())),
        )
        .await;
        let updating = service.clone();
        let task = tokio::spawn(async move { updating.update_lm_bank_from(&held, &held).await });
        tokio::time::timeout(std::time::Duration::from_secs(10), asked.notified())
            .await
            .unwrap();
        assert_eq!(
            service.restore_lm_bank().unwrap_err().message,
            "指纹库正在更新"
        );
        answer.notify_one();
        assert_eq!(task.await.unwrap().unwrap()["result"], "updated");
        assert!(dir.path().join(CACHE).exists());
        let restored = service.restore_lm_bank().unwrap();
        assert_eq!(restored["source"], "builtin");
        assert!(!dir.path().join(CACHE).exists());
        assert_eq!(service.lm_resource().unwrap().version()["revision"], pinned);
        // The built-in bank is restored to itself.
        assert_eq!(service.restore_lm_bank().unwrap(), restored);
    }
    #[tokio::test]
    async fn a_restore_whose_state_cannot_be_saved_keeps_the_downloaded_bank() {
        let newer_rev = "7777777000000000000000000000000000000000";
        let newer = retime_bundle("2099-01-01T00:00:00Z", newer_rev);
        let (source, _) = mock_upstream(unpack(&newer).unwrap()).await;
        let (dir, service) = fixture();
        let updated = service.update_lm_bank_from(&source, &source).await.unwrap();
        assert_eq!(updated["source"], "cache");
        assert_eq!(updated["result"], "updated");
        let downloaded = std::fs::read(dir.path().join(CACHE)).unwrap();

        // The state file changed under the service, which saves nothing over it.
        let mut external = std::fs::read(&service.0.path).unwrap();
        external.push(b' ');
        std::fs::write(&service.0.path, &external).unwrap();
        assert!(service.restore_lm_bank().is_err());
        assert_eq!(std::fs::read(&service.0.path).unwrap(), external);
        assert_eq!(std::fs::read(dir.path().join(CACHE)).unwrap(), downloaded);
        assert_eq!(status(&mut service.0.data.lock()), updated);
        assert_eq!(
            service.lm_resource().unwrap().version()["revision"],
            newer_rev
        );

        // The download is still there to go back from, once the state is
        // read as it now is.
        let reread = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut reread.0.data.lock()), updated);
        let restored = reread.restore_lm_bank().unwrap();
        assert_eq!(restored["source"], "builtin");
        for key in ["checkedAt", "updatedAt", "result", "error"] {
            assert!(restored[key].is_null(), "{key}");
        }
        assert!(!dir.path().join(CACHE).exists());
    }
    #[tokio::test]
    async fn data_scored_by_files_this_build_lacks_installs_and_stays_marked_after_restart() {
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        let newer_rev = "7777777000000000000000000000000000000000";
        let mut newer = unpack(&retime_bundle("2099-01-01T00:00:00Z", newer_rev)).unwrap();
        // Upstream has moved on to another SDK: a file changed, others came
        // in a directory of their own, and the transport is none of this
        // build's business.
        newer.sdk = Some(UPSTREAM_SDK.into());
        for (path, sha) in [
            ("sdk/rust/src/analysis.rs", "1".repeat(40)),
            ("sdk/rust/src/later.rs", "2".repeat(40)),
            ("sdk/rust/src/later/kernel.rs", "3".repeat(40)),
            ("sdk/rust/src/later/mod.rs", "4".repeat(40)),
            ("sdk/rust/src/request.rs", "5".repeat(40)),
            ("shared/tokenizer-usage.ts", "6".repeat(40)),
            ("shared/rerank.ts", "7".repeat(40)),
        ] {
            newer.algorithm[path] = sha.into();
        }
        let mut scoring = newer.algorithm.clone();
        for path in ["sdk/rust/src/request.rs", "shared/rerank.ts"] {
            scoring.as_object_mut().unwrap().remove(path);
        }
        let (source, requests) = mock_upstream(newer).await;
        let (dir, service) = fixture();
        let updated = service.update_lm_bank_from(&source, &source).await.unwrap();
        assert_eq!(updated["result"], "updated");
        assert_eq!(updated["source"], "cache");
        assert_eq!(updated["version"]["revision"], newer_rev);
        assert_eq!(
            updated["compat"],
            json!({"exact":false,"sdk":manifest["sdk"],"upstreamSdk":UPSTREAM_SDK})
        );
        // The directory was read as a tree of its own.
        assert!(requests
            .lock()
            .contains(&format!("/git/trees/{}", git_blob_digest(b"later"))));
        // What the bundle keeps is upstream's list, not this build's pins.
        let cached = unpack(&std::fs::read(dir.path().join(CACHE)).unwrap()).unwrap();
        assert_eq!(cached.algorithm, scoring);
        assert_eq!(cached.sdk.as_deref(), Some(UPSTREAM_SDK));

        let restarted = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut restarted.0.data.lock()), updated);
        assert_eq!(
            restarted.lm_resource().unwrap().metadata["compat"],
            updated["compat"]
        );
    }
    #[tokio::test]
    async fn a_downgrade_not_scored_as_upstream_did_is_reported_and_dequeues_nothing() {
        let port = server(|_| async { fingerprint_response(&lm_sample(0)) }).await;
        // Scored upstream by another file, or by the same files of another SDK.
        let moved_on: [fn(&mut Bundle); 2] = [
            |other: &mut Bundle| {
                other.algorithm["sdk/rust/src/analysis.rs"] = "changed-scoring".into()
            },
            |other: &mut Bundle| other.sdk = Some(UPSTREAM_SDK.into()),
        ];
        for move_on in moved_on {
            let (dir, service) = fixture();
            let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
            ua(&service, ClientId::Codex);
            let mut other = unpack(BUNDLE).unwrap();
            other.revision = "7777777000000000000000000000000000000000".into();
            move_on(&mut other);
            std::fs::write(dir.path().join(CACHE), pack(&other)).unwrap();
            service.0.data.lock().lm_status = None;

            let round = automatic_downgrade_round(&service, &id).await;
            assert_eq!(round.job.status, "completed");
            let report = round.job.report.as_ref().unwrap();
            assert_eq!(report["disposition"], "downgrade");
            assert_eq!(report["bank_version"]["compat"]["exact"], false);
            let state = service.state(ClientId::Codex, &id).unwrap();
            assert!(state.degraded.is_empty());
            let gateway = service.gateway(ClientId::Codex).unwrap();
            assert!(gateway.test_candidates().unwrap()[0].queued);

            // The same round on the files upstream scored with, of its SDK,
            // takes it out.
            std::fs::remove_file(dir.path().join(CACHE)).unwrap();
            service.0.data.lock().lm_status = None;
            service.0.clock.fetch_add(10 * 60_000, Ordering::SeqCst);
            let round = automatic_downgrade_round(&service, &id).await;
            assert_eq!(
                round.job.report.as_ref().unwrap()["bank_version"]["compat"]["exact"],
                true
            );
            assert!(service.state(ClientId::Codex, &id).unwrap().degraded[&id].queue_removed);
            assert!(!gateway.test_candidates().unwrap()[0].queued);
        }
    }
    #[test]
    fn package_version_reads_the_package_table_alone() {
        for written in [
            "[package]\nname = \"lmfpd\"\nversion = \"0.4.0\"\n[dependencies]\nversion = \"1\"\n",
            // As TOML may write it: a comment after it, other quotes, other spacing.
            "[package]\nversion = \"0.4.0\" # the SDK's\n",
            "[package]\nversion='0.4.0'\n",
            "package = { name = \"lmfpd\", version = \"0.4.0\" }\n",
        ] {
            assert_eq!(
                package_version(written).as_deref(),
                Some("0.4.0"),
                "{written}"
            );
        }
        for untold in [
            "[dependencies]\nversion = \"1\"\n",
            "[package]\nname = \"lmfpd\"\n[dependencies]\nversion = \"1\"\n",
            "[package]\nversion = \"<script>\"\n",
            "[package]\nversion = \"\"\n",
            "[package]\nversion.workspace = true\n",
            "[package]\nversion = 4\n",
            "[package\nversion = \"0.4.0\"\n",
        ] {
            assert!(package_version(untold).is_none(), "{untold}");
        }
    }
    #[tokio::test]
    async fn an_update_whose_sdk_version_cannot_be_told_installs_and_says_it_is_unknown() {
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        let newer_rev = "7777777000000000000000000000000000000000";
        // The very files this build pins, in a package that writes no version.
        let mut newer = unpack(&retime_bundle("2099-01-01T00:00:00Z", newer_rev)).unwrap();
        newer.sdk = None;
        let (source, _) = mock_upstream(newer).await;
        let (dir, service) = fixture();
        let updated = service.update_lm_bank_from(&source, &source).await.unwrap();
        assert_eq!(updated["result"], "updated");
        assert!(updated["error"].is_null());
        assert_eq!(updated["version"]["revision"], newer_rev);
        assert_eq!(
            updated["compat"],
            json!({"exact":false,"sdk":manifest["sdk"],"upstreamSdk":null})
        );
        let cached = unpack(&std::fs::read(dir.path().join(CACHE)).unwrap()).unwrap();
        assert_eq!(cached.sdk, None);
        assert_eq!(cached.algorithm, manifest["algorithm"]);
        let restarted = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut restarted.0.data.lock()), updated);
    }
    #[tokio::test]
    async fn corrupt_cache_fallback_refreshes_cached_status_and_relaxed_scheduler_catalog() {
        let bundled = unpack(BUNDLE).unwrap();
        let pinned_revision = bundled.revision.clone();
        let corrupt_rev = "64d4227000000000000000000000000000000000";
        let mut corrupt = unpack(BUNDLE).unwrap();
        corrupt.revision = corrupt_rev.into();
        // Metadata is valid for initial_status, but omits glm-5.4 and has an unreadable detector.
        let subset: Vec<_> = corrupt.bank["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["id"] == "claude-haiku-4.5")
            .cloned()
            .collect();
        assert_eq!(subset.len(), 1);
        corrupt.bank["models"] = json!(subset);
        corrupt.detector = "not-valid-base64!!!".into();

        let hits = Arc::new(AtomicUsize::new(0));
        let count = hits.clone();
        let port = server(move |_| {
            let count = count.clone();
            async move {
                let n = count.fetch_add(1, Ordering::SeqCst);
                // First request passes (start), second fails retryably, third passes (retry).
                let text = if n == 1 {
                    "1, 2, 3".into()
                } else {
                    lm_sample(0)
                };
                protocol_response("responses", &text, json!({}))
            }
        })
        .await;
        let (dir, service) = fixture();
        std::fs::write(dir.path().join(CACHE), pack(&corrupt)).unwrap();
        let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
        ua(&service, ClientId::Codex);
        service
            .set_platform(
                ClientId::Codex,
                PlatformSettings {
                    verdict_mode: VerdictMode::Relaxed,
                    degraded_model_id: "glm-5.4".into(),
                    ..PlatformSettings::default()
                },
            )
            .unwrap();
        enable_detection(&service, dir.path(), &id, "fixed", 5);

        // Query status and tick relaxed-mode scheduler before any detection loads the full bundle.
        let before = service.state(ClientId::Codex, &id).unwrap();
        assert_eq!(before.banks["lmDetector"]["source"], "cache");
        assert_eq!(
            before.banks["lmDetector"]["version"]["revision"],
            corrupt_rev
        );
        assert!(!downgrade::bank_contains(
            &before.banks["lmDetector"],
            "glm-5.4"
        ));
        service.tick(service.now(), false).unwrap();
        let stale_sched = service.state(ClientId::Codex, &id).unwrap();
        assert_eq!(stale_sched.detection_status[0].status, "modelsUnavailable");

        // Trigger normal detection: lm_resource_for evicts the corrupt cache, falls back to
        // built-in, and refreshes data.lm_status immediately.
        let job = service
            .start(fingerprint_request(&service, &id, 1))
            .unwrap();
        let during = service.state(ClientId::Codex, &id).unwrap();
        assert_eq!(during.banks["lmDetector"]["source"], "builtin");
        assert_eq!(
            during.banks["lmDetector"]["version"]["revision"],
            pinned_revision
        );
        assert!(downgrade::bank_contains(
            &during.banks["lmDetector"],
            "glm-5.4"
        ));
        assert!(!dir.path().join(CACHE).exists());

        let done = completed(&service, &job.id).await;
        assert_eq!(done.job.status, "completed");
        service.tick(service.now() + 1_000, false).unwrap();
        let refreshed = service.state(ClientId::Codex, &id).unwrap();
        assert_eq!(refreshed.detection_status[0].status, "waiting");

        // Retry path: start a job that finishes retryably (releasing self.0.lm), plant a
        // corrupt cache on disk, query status first so data.lm_status caches it, then retry.
        let retry_job = service
            .start(fingerprint_request(&service, &id, 1))
            .unwrap();
        assert!(completed(&service, &retry_job.id).await.job.can_retry);
        assert!(service.0.lm.lock().is_none());
        std::fs::write(dir.path().join(CACHE), pack(&corrupt)).unwrap();
        service.0.data.lock().lm_status = None;
        let before_retry = service.state(ClientId::Codex, &id).unwrap();
        assert_eq!(before_retry.banks["lmDetector"]["source"], "cache");
        assert_eq!(
            before_retry.banks["lmDetector"]["version"]["revision"],
            corrupt_rev
        );
        service.retry(&retry_job.id).unwrap();
        let after_retry_start = service.state(ClientId::Codex, &id).unwrap();
        assert_eq!(after_retry_start.banks["lmDetector"]["source"], "builtin");
        assert_eq!(
            after_retry_start.banks["lmDetector"]["version"]["revision"],
            pinned_revision
        );
        assert!(downgrade::bank_contains(
            &after_retry_start.banks["lmDetector"],
            "glm-5.4"
        ));
        assert!(!dir.path().join(CACHE).exists());
        assert_eq!(
            completed(&service, &retry_job.id).await.job.status,
            "completed"
        );

        // Bad-tokenizer cache: query status first, automatic load keeps cache, manual load
        // evicts it, refreshes data.lm_status, and notifies subscribers.
        let mut bad_tok = unpack(BUNDLE).unwrap();
        let bad_tok_rev = "8888888000000000000000000000000000000000";
        bad_tok.revision = bad_tok_rev.into();
        bad_tok.tokenizer["classes"][0]["counts"] = json!([]);
        std::fs::write(dir.path().join(CACHE), pack(&bad_tok)).unwrap();
        let reloaded = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut reloaded.0.data.lock())["source"], "cache");
        assert_eq!(
            status(&mut reloaded.0.data.lock())["version"]["revision"],
            bad_tok_rev
        );
        let mut events = reloaded.subscribe();
        assert_eq!(
            reloaded.lm_resource_for(false).unwrap().metadata["source"],
            "cache"
        );
        assert!(events.try_recv().is_err());
        let fallback = reloaded.lm_resource_for(true).unwrap();
        assert_eq!(fallback.metadata["source"], "builtin");
        assert!(events.try_recv().is_ok());
        assert_eq!(status(&mut reloaded.0.data.lock())["source"], "builtin");
        assert_eq!(
            status(&mut reloaded.0.data.lock())["version"]["revision"],
            pinned_revision
        );
        assert!(!dir.path().join(CACHE).exists());

        // Automatic scheduled detection (lm_resource_for(false)) with a corrupt-detector cache
        // must also evict it, refresh data.lm_status, and notify subscribers.
        std::fs::write(dir.path().join(CACHE), pack(&corrupt)).unwrap();
        let auto_svc = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        auto_svc
            .set_platform(
                ClientId::Codex,
                PlatformSettings {
                    verdict_mode: VerdictMode::Strict,
                    ..PlatformSettings::default()
                },
            )
            .unwrap();
        let before_auto = auto_svc.state(ClientId::Codex, &id).unwrap();
        assert_eq!(before_auto.banks["lmDetector"]["source"], "cache");
        assert_eq!(
            before_auto.banks["lmDetector"]["version"]["revision"],
            corrupt_rev
        );
        let mut auto_events = auto_svc.subscribe();
        auto_svc.tick(auto_svc.now(), false).unwrap();
        // Advance past the 5-minute fixed interval so tick launches an automatic job.
        auto_svc.tick(auto_svc.now() + 6 * 60_000, false).unwrap();
        assert!(auto_events.try_recv().is_ok());
        let after_auto = auto_svc.state(ClientId::Codex, &id).unwrap();
        assert_eq!(after_auto.banks["lmDetector"]["source"], "builtin");
        assert_eq!(
            after_auto.banks["lmDetector"]["version"]["revision"],
            pinned_revision
        );
        assert!(downgrade::bank_contains(
            &after_auto.banks["lmDetector"],
            "glm-5.4"
        ));
        assert!(!dir.path().join(CACHE).exists());
        let auto_job_id = after_auto.jobs[0].id.clone();
        assert_eq!(
            completed(&auto_svc, &auto_job_id).await.job.status,
            "completed"
        );

        // Even when start() fails after lm_resource_for evicts a corrupt cache (e.g. target model
        // is still absent from built-in), data.lm_status is refreshed, subscribers are notified,
        // and self.0.lm is released cleanly.
        std::fs::write(dir.path().join(CACHE), pack(&corrupt)).unwrap();
        let failing_start = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        failing_start
            .set_platform(
                ClientId::Codex,
                PlatformSettings {
                    verdict_mode: VerdictMode::Relaxed,
                    degraded_model_id: "not-in-any-bank".into(),
                    ..PlatformSettings::default()
                },
            )
            .unwrap();
        assert_eq!(
            failing_start.state(ClientId::Codex, &id).unwrap().banks["lmDetector"]["source"],
            "cache"
        );
        let mut fail_events = failing_start.subscribe();
        assert!(failing_start
            .start(fingerprint_request(&failing_start, &id, 1))
            .is_err());
        assert!(fail_events.try_recv().is_ok());
        assert!(failing_start.0.lm.lock().is_none());
        let after_fail = failing_start.state(ClientId::Codex, &id).unwrap();
        assert_eq!(after_fail.banks["lmDetector"]["source"], "builtin");
        assert_eq!(
            after_fail.banks["lmDetector"]["version"]["revision"],
            pinned_revision
        );
        assert!(!dir.path().join(CACHE).exists());

        // When update_lm_bank_from evicts a corrupt cache before waiting on the network,
        // data.lm_status and relaxed-mode scheduling recover immediately while lm_updating stays true.
        std::fs::write(dir.path().join(CACHE), pack(&corrupt)).unwrap();
        let inflight = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        inflight
            .set_platform(
                ClientId::Codex,
                PlatformSettings {
                    verdict_mode: VerdictMode::Relaxed,
                    degraded_model_id: "glm-5.4".into(),
                    ..PlatformSettings::default()
                },
            )
            .unwrap();
        assert_eq!(
            inflight.state(ClientId::Codex, &id).unwrap().banks["lmDetector"]["source"],
            "cache"
        );
        inflight.tick(inflight.now(), false).unwrap();
        assert_eq!(
            inflight
                .state(ClientId::Codex, &id)
                .unwrap()
                .detection_status[0]
                .status,
            "modelsUnavailable"
        );
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let entered_srv = entered.clone();
        let release_srv = release.clone();
        let rev_srv = pinned_revision.clone();
        let slow_port = server(move |_| {
            let entered = entered_srv.clone();
            let release = release_srv.clone();
            let rev = rev_srv.clone();
            async move {
                entered.notify_one();
                release.notified().await;
                response(200, "application/json", json!({"sha": rev}).to_string())
            }
        })
        .await;
        let slow_source = format!("http://127.0.0.1:{slow_port}");
        let update_svc = inflight.clone();
        let update_url = slow_source.clone();
        let update_task = tokio::spawn(async move {
            update_svc
                .update_lm_bank_from(&update_url, &update_url)
                .await
        });
        tokio::time::timeout(std::time::Duration::from_secs(10), entered.notified())
            .await
            .unwrap();
        let mid = inflight.state(ClientId::Codex, &id).unwrap();
        assert_eq!(mid.banks["lmDetector"]["source"], "builtin");
        assert_eq!(
            mid.banks["lmDetector"]["version"]["revision"],
            pinned_revision
        );
        assert_eq!(mid.banks["lmDetector"]["updating"], true);
        assert!(mid.banks["lmDetector"]["error"].is_null());
        assert!(mid.banks["lmDetector"]["result"].is_null());
        assert!(downgrade::bank_contains(
            &mid.banks["lmDetector"],
            "glm-5.4"
        ));
        assert!(!dir.path().join(CACHE).exists());
        inflight.tick(inflight.now() + 1_000, false).unwrap();
        assert_eq!(
            inflight
                .state(ClientId::Codex, &id)
                .unwrap()
                .detection_status[0]
                .status,
            "waiting"
        );
        release.notify_one();
        let done_update = update_task.await.unwrap().unwrap();
        assert_eq!(done_update["result"], "up-to-date");
        assert_eq!(done_update["source"], "builtin");
        assert_eq!(done_update["updating"], false);
        assert!(inflight.0.lm.lock().is_none());
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_update_and_detection_preserve_lock_order_and_status() {
        let newer_rev = "7777777000000000000000000000000000000000";
        let newer = retime_bundle("2099-01-01T00:00:00Z", newer_rev);
        let (source, _) = mock_upstream(unpack(&newer).unwrap()).await;
        let port =
            server(|_| async { protocol_response("responses", &lm_sample(0), json!({})) }).await;

        for round in 0..4 {
            let (dir, service) = fixture();
            let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
            ua(&service, ClientId::Codex);
            let barrier = Arc::new(std::sync::Barrier::new(4));

            let svc_loader = service.clone();
            let b_loader = barrier.clone();
            let loader = tokio::task::spawn_blocking(move || {
                b_loader.wait();
                for i in 0..8 {
                    let res = svc_loader.lm_resource_for(i % 2 == 0).unwrap();
                    assert!(matches!(
                        res.metadata["source"].as_str(),
                        Some("builtin" | "cache")
                    ));
                    svc_loader.cleanup_idle_resources();
                }
            });

            let svc_reader = service.clone();
            let b_reader = barrier.clone();
            let reader_id = id.clone();
            let reader = tokio::task::spawn_blocking(move || {
                b_reader.wait();
                for _ in 0..16 {
                    let st = svc_reader.state(ClientId::Codex, &reader_id).unwrap();
                    assert!(matches!(
                        st.banks["lmDetector"]["source"].as_str(),
                        Some("builtin" | "cache")
                    ));
                }
            });

            let svc_job = service.clone();
            let b_job = barrier.clone();
            let job_id_prov = id.clone();
            let runner = tokio::spawn(async move {
                tokio::task::spawn_blocking(move || b_job.wait())
                    .await
                    .unwrap();
                let job = svc_job
                    .start(fingerprint_request(&svc_job, &job_id_prov, 1))
                    .unwrap();
                assert_eq!(completed(&svc_job, &job.id).await.job.status, "completed");
            });

            let svc_upd = service.clone();
            let url = source.clone();
            let b_upd = barrier.clone();
            let updater = tokio::spawn(async move {
                tokio::task::spawn_blocking(move || b_upd.wait())
                    .await
                    .unwrap();
                svc_upd.update_lm_bank_from(&url, &url).await.unwrap()
            });

            let (upd_res, _, _, _) = tokio::try_join!(updater, runner, loader, reader).unwrap();
            assert_eq!(upd_res["result"], "updated", "round {round}");
            assert_eq!(upd_res["source"], "cache", "round {round}");
            assert_eq!(upd_res["version"]["revision"], newer_rev, "round {round}");
            assert_eq!(upd_res["updating"], false, "round {round}");

            let final_state = service.state(ClientId::Codex, &id).unwrap();
            assert_eq!(final_state.banks["lmDetector"]["source"], "cache");
            assert_eq!(
                final_state.banks["lmDetector"]["version"]["revision"],
                newer_rev
            );
            assert_eq!(final_state.banks["lmDetector"]["updating"], false);
            assert!(
                service.0.lm.lock().is_none(),
                "round {round}: idle lm leaked"
            );
        }
    }
    #[tokio::test]
    async fn update_evicts_corrupt_tokenizer_cache_for_builtin_and_remote_revisions() {
        let bundled = unpack(BUNDLE).unwrap();
        let pinned_revision = bundled.revision.clone();

        // Case 1: corrupt-tokenizer cache matches built-in & remote revision -> evicted,
        // falls back to built-in without re-downloading.
        let (builtin_source, builtin_requests) = mock_upstream(unpack(BUNDLE).unwrap()).await;
        let (dir, service) = fixture();
        let mut bad_tok_builtin = unpack(BUNDLE).unwrap();
        bad_tok_builtin.tokenizer["classes"][0]["counts"] = json!([]);
        std::fs::write(dir.path().join(CACHE), pack(&bad_tok_builtin)).unwrap();
        let cold = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut cold.0.data.lock())["source"], "cache");
        // Even if a prior non-tokenizer load cached the resource in RAM, manual update validates tokenizer.
        assert_eq!(
            cold.lm_resource_for(false).unwrap().metadata["source"],
            "cache"
        );
        let updated = cold
            .update_lm_bank_from(&builtin_source, &builtin_source)
            .await
            .unwrap();
        assert_eq!(updated["result"], "up-to-date");
        assert_eq!(updated["source"], "builtin");
        assert_eq!(updated["version"]["revision"], pinned_revision);
        assert!(updated["error"].is_null());
        assert_eq!(*builtin_requests.lock(), vec!["/commits/main"]);
        assert!(!dir.path().join(CACHE).exists());
        let restarted = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut restarted.0.data.lock()), updated);
        let loaded = restarted.lm_resource().unwrap();
        assert_eq!(loaded.metadata["source"], "builtin");
        assert!(loaded.tokenizer.is_some());

        // Case 2: corrupt-tokenizer cache matches a newer remote revision != built-in ->
        // evicted and re-downloaded to repair the cache instead of claiming "up-to-date".
        let remote_rev = "1".repeat(40);
        let mut remote_bundle = unpack(BUNDLE).unwrap();
        remote_bundle.revision = remote_rev.clone();
        let (remote_source, remote_requests) = mock_upstream(remote_bundle).await;
        let mut bad_tok_remote = unpack(BUNDLE).unwrap();
        bad_tok_remote.revision = remote_rev.clone();
        bad_tok_remote.tokenizer["classes"][0]["counts"] = json!([]);
        std::fs::write(dir.path().join(CACHE), pack(&bad_tok_remote)).unwrap();
        let broken = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut broken.0.data.lock())["source"], "cache");
        assert_eq!(
            status(&mut broken.0.data.lock())["version"]["revision"],
            remote_rev
        );
        assert_eq!(
            broken.lm_resource_for(false).unwrap().metadata["source"],
            "cache"
        );
        let repaired = broken
            .update_lm_bank_from(&remote_source, &remote_source)
            .await
            .unwrap();
        assert_eq!(repaired["result"], "updated");
        assert_eq!(repaired["source"], "cache");
        assert_eq!(repaired["version"]["revision"], remote_rev);
        assert!(repaired["error"].is_null());
        assert_eq!(
            remote_requests
                .lock()
                .iter()
                .filter(|path| path.contains("/data/"))
                .count(),
            3
        );
        assert!(dir.path().join(CACHE).exists());
        let restarted = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut restarted.0.data.lock()), repaired);
        let loaded = restarted.lm_resource().unwrap();
        assert_eq!(loaded.metadata["source"], "cache");
        assert_eq!(loaded.version()["revision"], remote_rev);
        assert!(loaded.tokenizer.is_some());
    }
    #[tokio::test]
    async fn superseded_remote_bundle_is_not_installed_or_reported_as_updated() {
        let pinned_revision = unpack(BUNDLE).unwrap().revision;
        let older_rev = "64d4227000000000000000000000000000000000";
        let older = retime_bundle("2026-11-30T20:33:39.651864+00:00", older_rev);
        assert_eq!(load(&older, true).unwrap().version()["revision"], older_rev);

        let (dir, service) = fixture();
        // Direct install refuses to write a bundle older than the built-in manifest.
        assert!(service.install_lm_bundle(older.clone()).unwrap().is_none());
        assert!(!dir.path().join(CACHE).exists());

        // Full update + post-install cold-load path starting from built-in.
        let (older_source, requests) = mock_upstream(unpack(&older).unwrap()).await;
        let res = service
            .update_lm_bank_from(&older_source, &older_source)
            .await
            .unwrap();
        assert_eq!(res["result"], "up-to-date");
        assert_eq!(res["source"], "builtin");
        assert_eq!(res["version"]["revision"], pinned_revision);
        assert!(res["updatedAt"].is_null());
        assert!(res["error"].is_null());
        assert_eq!(
            requests
                .lock()
                .iter()
                .filter(|path| path.contains("/data/"))
                .count(),
            3
        );
        assert!(!dir.path().join(CACHE).exists());

        let restarted = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut restarted.0.data.lock()), res);
        let cold_status = initial_status(dir.path());
        assert_eq!(cold_status["source"], "builtin");
        assert_eq!(cold_status["version"]["revision"], pinned_revision);
        let loaded = restarted.lm_resource().unwrap();
        assert_eq!(loaded.metadata["source"], "builtin");
        assert_eq!(loaded.version()["revision"], pinned_revision);
        assert!(!dir.path().join(CACHE).exists());

        // An existing newer cache is preserved intact when upstream serves a superseded bundle.
        let newer_rev = "7777777000000000000000000000000000000000";
        let newer = retime_bundle("2099-01-01T00:00:00Z", newer_rev);
        std::fs::write(dir.path().join(CACHE), &newer).unwrap();
        assert!(service.install_lm_bundle(older.clone()).unwrap().is_none());
        assert_eq!(std::fs::read(dir.path().join(CACHE)).unwrap(), newer);

        let with_newer = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        let kept = with_newer
            .update_lm_bank_from(&older_source, &older_source)
            .await
            .unwrap();
        assert_eq!(kept["result"], "up-to-date");
        assert_eq!(kept["source"], "cache");
        assert_eq!(kept["version"]["revision"], newer_rev);
        assert!(kept["error"].is_null());
        assert_eq!(std::fs::read(dir.path().join(CACHE)).unwrap(), newer);
        let restarted = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut restarted.0.data.lock()), kept);
        assert_eq!(
            restarted.lm_resource().unwrap().version()["revision"],
            newer_rev
        );

        // An older remote bundle that also has a corrupt tokenizer still fails validation
        // rather than reporting "up-to-date".
        let mut older_bad_tok = unpack(&older).unwrap();
        older_bad_tok.tokenizer["classes"][0]["counts"] = json!([]);
        assert!(service.install_lm_bundle(pack(&older_bad_tok)).is_err());
        let (bad_older_source, _) = mock_upstream(older_bad_tok).await;
        let (dir_bad, svc_bad) = fixture();
        let failed = svc_bad
            .update_lm_bank_from(&bad_older_source, &bad_older_source)
            .await
            .unwrap();
        assert_eq!(failed["result"], "failed");
        assert!(failed["error"].is_string());
        assert!(!dir_bad.path().join(CACHE).exists());

        // Corrupt cache on disk when upstream serves a superseded bundle: corrupt cache is
        // evicted, superseded bundle is not installed, and status recovers to builtin.
        let mut corrupt = unpack(BUNDLE).unwrap();
        corrupt.revision = "64d4227000000000000000000000000000000001".into();
        corrupt.detector = "not-valid-base64!!!".into();
        std::fs::write(dir_bad.path().join(CACHE), pack(&corrupt)).unwrap();
        let corrupt_svc = Service::new(dir_bad.path(), svc_bad.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut corrupt_svc.0.data.lock())["source"], "cache");
        let recovered = corrupt_svc
            .update_lm_bank_from(&older_source, &older_source)
            .await
            .unwrap();
        assert_eq!(recovered["result"], "up-to-date");
        assert_eq!(recovered["source"], "builtin");
        assert_eq!(recovered["version"]["revision"], pinned_revision);
        assert!(recovered["error"].is_null());
        assert!(!dir_bad.path().join(CACHE).exists());
        let cold = Service::new(dir_bad.path(), svc_bad.0.gateways.clone()).unwrap();
        assert_eq!(status(&mut cold.0.data.lock())["source"], "builtin");
        assert_eq!(cold.lm_resource().unwrap().metadata["source"], "builtin");

        // Timezone-offset timestamps compare by UTC instant: 1ms before manifest is superseded,
        // exact same instant is not superseded.
        let tz_earlier = retime_bundle(
            &built_in_moved(-1),
            "64d4227000000000000000000000000000000002",
        );
        let tz_equal = retime_bundle(
            &built_in_moved(0),
            "64d4227000000000000000000000000000000003",
        );
        let (dir_tz, svc_tz) = fixture();
        assert!(svc_tz.install_lm_bundle(tz_earlier).unwrap().is_none());
        assert!(!dir_tz.path().join(CACHE).exists());
        assert!(svc_tz.install_lm_bundle(tz_equal).unwrap().is_some());
        assert!(dir_tz.path().join(CACHE).exists());
        assert_eq!(
            initial_status(dir_tz.path())["version"]["revision"],
            "64d4227000000000000000000000000000000003"
        );
    }
}
