use super::{compat::string, failure};
use crate::storage::{self, Result};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub const CACHE_FILE: &str = "modeltrace-bank.json";
const CACHE_LIMIT: u64 = 16 * 1024 * 1024;

pub fn cache_path(directory: &Path) -> PathBuf {
    directory.join(CACHE_FILE)
}

pub fn write_cache(directory: &Path, raw: &[u8]) -> Result<()> {
    storage::atomic_write_bounded(&cache_path(directory), raw, None, CACHE_LIMIT)
}

fn vector(value: &Value, n: usize, predicate: impl Fn(f64) -> bool) -> bool {
    value.as_array().is_some_and(|v| {
        v.len() == n
            && v.iter()
                .all(|v| v.as_f64().is_some_and(|v| v.is_finite() && predicate(v)))
    })
}
fn matrix(value: &Value, n: usize, dim: usize) -> bool {
    value
        .as_array()
        .is_some_and(|v| v.len() == n && v.iter().all(|row| vector(row, dim, |_| true)))
}
pub fn validate(value: &Value) -> Result<()> {
    let invalid = || failure("指纹库数据无效");
    let models = value["models"].as_array().ok_or_else(invalid)?;
    let robust = &value["robust"];
    let method = &value["method"];
    if value["schema"] != "robust-number-fingerprint-bank"
        || chrono::DateTime::parse_from_rfc3339(string(&value["built_at"])).is_err()
        || value["minimum_valid_numbers"] != 80
        || value["recommended_queries"] != 3
        || method["range"] != json!([1, 355])
        || method["alpha"] != 0.5
        || method["ordered_block_weight"] != 0.25
        || models.is_empty()
        || models.len() > 256
        || robust["robust_ready"] != true
    {
        return Err(invalid());
    }
    let mut ids = BTreeSet::new();
    for model in models {
        for field in ["id", "display_name", "family", "family_name"] {
            if model[field]
                .as_str()
                .is_none_or(|v| v.is_empty() || v.chars().count() > 256)
            {
                return Err(invalid());
            }
        }
        if !ids.insert(string(&model["id"]))
            || !vector(&model["counts"], 355, |v| {
                (0.0..=9007199254740991.0).contains(&v) && v.trunc() == v
            })
        {
            return Err(invalid());
        }
    }
    if robust["model_order"] != json!(models.iter().map(|m| &m["id"]).collect::<Vec<_>>()) {
        return Err(invalid());
    }
    for (key, dim) in [("hellinger", 355), ("ordered_blocks", 74)] {
        let feature = &robust[key];
        let basis = &feature["nuisance_basis"];
        if !vector(&feature["feature_mean"], dim, |_| true)
            || !vector(&feature["feature_scale"], dim, |v| v > 0.0)
            || basis
                .as_array()
                .is_none_or(|v| v.len() > dim || !matrix(basis, v.len(), dim))
            || !matrix(&feature["centroids"], models.len(), dim)
        {
            return Err(invalid());
        }
    }
    let ordered = &robust["ordered_blocks"];
    if ordered["weight"] != 0.25
        || ordered["environment_centroids"]
            .as_array()
            .is_none_or(|env| {
                env.is_empty()
                    || env.len() > 256
                    || !env.iter().all(|v| matrix(v, models.len(), 74))
            })
    {
        return Err(invalid());
    }
    for count in ["1", "2", "3"] {
        let c = &value["calibration"][count];
        if !c["beta"].as_f64().is_some_and(|v| v.is_finite() && v > 0.0)
            || !c["cv_accuracy"]
                .as_f64()
                .is_some_and(|v| v.is_finite() && (0.0..=1.0).contains(&v))
        {
            return Err(invalid());
        }
    }
    Ok(())
}
pub fn git_blob_digest(raw: &[u8]) -> String {
    let mut hash = Sha1::new();
    hash.update(format!("blob {}\0", raw.len()));
    hash.update(raw);
    format!("{:x}", hash.finalize())
}

fn compatible_blob(manifest: &Value, name: &str, blob: &Value) -> bool {
    let file = &manifest["files"][name];
    blob == &file["gitBlob"]
        || file["compatibleGitBlobs"]
            .as_array()
            .is_some_and(|known| known.contains(blob))
}

fn cached_data(data: &Value, saved: &super::types::SavedBank) -> Option<super::modeltrace::Bank> {
    let (Some(version), Some(provenance)) = (&saved.version, &saved.provenance) else {
        return None;
    };
    let manifest = super::modeltrace::manifest();
    let valid = version["analyzer_version"] == manifest["analyzerVersion"]
        && ["core", "challenge"]
            .iter()
            .all(|key| compatible_blob(&manifest, key, &provenance[format!("{key}_blob")]));
    if valid {
        super::modeltrace::Bank::from_value(data, version.clone()).ok()
    } else {
        None
    }
}
/// Whether the bank bundled with this build was built after the downloaded one.
fn superseded(saved: &super::types::SavedBank) -> bool {
    let at = |value: &Value| chrono::DateTime::parse_from_rfc3339(string(value)).ok();
    let cached = saved.version.as_ref().and_then(|v| at(&v["built_at"]));
    at(&super::modeltrace::manifest()["builtAt"])
        .zip(cached)
        .is_some_and(|(bundled, cached)| bundled > cached)
}
pub(super) struct Resource {
    pub snapshot: Result<std::sync::Arc<super::modeltrace::Bank>>,
    pub metadata: Value,
}
impl Resource {
    fn load_cached(
        directory: Option<&Path>,
        saved: &super::types::SavedBank,
    ) -> (Option<super::modeltrace::Bank>, bool, bool) {
        let superseded = superseded(saved);
        if superseded {
            (
                None,
                saved.data.is_some() || saved.version.is_some(),
                superseded,
            )
        } else if let Some(data) = saved.data.as_ref() {
            (cached_data(data, saved), true, false)
        } else if saved.version.is_some() && saved.provenance.is_some() {
            if let Some(dir) = directory {
                let loaded = storage::read_bounded(&cache_path(dir), CACHE_LIMIT)
                    .ok()
                    .flatten()
                    .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                    .and_then(|data| cached_data(&data, saved));
                (loaded, true, false)
            } else {
                (None, false, false)
            }
        } else {
            (None, false, false)
        }
    }

    pub fn metadata_at(directory: Option<&Path>, saved: &super::types::SavedBank) -> Value {
        let (cached, had_cache, superseded) = Self::load_cached(directory, saved);
        if let Some(snapshot) = cached {
            return json!({
                "version": snapshot.version,
                "source": "cache",
                "models": snapshot.models.iter().map(|m| json!({"id":m.id,"name":m.display_name})).collect::<Vec<_>>(),
                "error": Value::Null,
            });
        }
        let mut meta = super::modeltrace::builtin_metadata();
        if had_cache && !superseded {
            meta["error"] = json!("指纹缓存校验失败，已使用内置库");
        }
        meta
    }

    pub fn load_at(directory: Option<&Path>, saved: &super::types::SavedBank) -> Self {
        let (cached, had_cache, superseded) = Self::load_cached(directory, saved);
        let from_cache = cached.is_some();
        let snapshot = cached
            .map(Ok)
            .unwrap_or_else(super::modeltrace::bundled_bank)
            .map(std::sync::Arc::new);
        let metadata = match &snapshot {
            Ok(snapshot) => json!({
                "version": snapshot.version,
                "source": if from_cache { "cache" } else { "builtin" },
                "models": snapshot.models.iter().map(|m| json!({"id":m.id,"name":m.display_name})).collect::<Vec<_>>(),
                "error": (had_cache && !from_cache && !superseded).then_some("指纹缓存校验失败，已使用内置库"),
            }),
            Err(error) => json!({"error":error.message,"models":[]}),
        };
        Self { snapshot, metadata }
    }
    #[cfg(test)]
    pub fn load(saved: &super::types::SavedBank) -> Self {
        Self::load_at(None, saved)
    }
    pub fn format_status(
        metadata: &Value,
        checked_at: Option<i64>,
        error: Option<&str>,
        updating: bool,
    ) -> Value {
        let mut status = metadata.clone();
        status["updating"] = updating.into();
        if status.get("version").is_some() {
            status["checkedAt"] = checked_at.into();
            if let Some(error) = error {
                status["error"] = error.into();
            }
        }
        status
    }
    #[cfg(test)]
    pub fn status(&self, checked_at: Option<i64>, error: Option<&str>, updating: bool) -> Value {
        Self::format_status(&self.metadata, checked_at, error, updating)
    }
}
async fn read(client: &reqwest::Client, url: &str) -> Result<Vec<u8>> {
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|_| failure("指纹库更新连接失败，请稍后重试"))?;
    if !response.status().is_success() {
        return Err(failure("指纹库更新被上游拒绝或限流，请稍后重试"));
    }
    if response
        .content_length()
        .is_some_and(|n| n > 8 * 1024 * 1024)
    {
        return Err(failure("指纹库文件过大"));
    }
    crate::download::body(
        &mut response,
        8 * 1024 * 1024,
        "指纹库下载中断",
        "指纹库文件过大",
    )
    .await
    .map_err(failure)
}
pub(super) async fn update() -> Result<(super::types::SavedBank, Vec<u8>, Resource)> {
    let client = crate::download::direct_client(10, Some(60), "vela fingerprint-bank")
        .map_err(|_| failure("无法创建指纹库连接"))?;
    let manifest = super::modeltrace::manifest();
    let commit: Value = serde_json::from_slice(
        &read(
            &client,
            "https://api.github.com/repos/Hanmo123/ModelTrace/commits/hanmo",
        )
        .await?,
    )
    .map_err(|_| failure("上游指纹库版本无效"))?;
    let revision = string(&commit["sha"]);
    if revision.len() != 40 || !revision.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(failure("上游指纹库版本无效"));
    }
    let tree: Value = serde_json::from_slice(
        &read(
            &client,
            &format!(
                "https://api.github.com/repos/Hanmo123/ModelTrace/git/trees/{revision}?recursive=1"
            ),
        )
        .await?,
    )
    .map_err(|_| failure("上游指纹库目录无效"))?;
    if tree["truncated"] == true {
        return Err(failure("上游指纹库目录不完整"));
    }
    let files = tree["tree"]
        .as_array()
        .ok_or_else(|| failure("上游指纹库目录无效"))?;
    let mut provenance = json!({});
    for name in ["core", "challenge", "bank"] {
        let file = files
            .iter()
            .find(|f| f["path"] == manifest["files"][name]["path"] && f["type"] == "blob")
            .ok_or_else(|| failure("上游指纹库缺少校验文件"))?;
        if name != "bank" && !compatible_blob(&manifest, name, &file["sha"]) {
            return Err(failure("上游指纹算法已变化，请升级应用后更新指纹库"));
        }
        provenance[format!("{name}_blob")] = file["sha"].clone();
    }
    let raw = read(&client, &format!("https://raw.githubusercontent.com/Hanmo123/ModelTrace/{revision}/data/unified_bank.json")).await?;
    if provenance["bank_blob"] != git_blob_digest(&raw) {
        return Err(failure("指纹库内容校验失败，已保留当前版本"));
    }
    let data: Value = serde_json::from_slice(&raw).map_err(|_| failure("指纹库 JSON 无效"))?;
    validate(&data)?;
    let version = json!({"revision":revision,"sha256":crate::storage::digest(&raw),"built_at":data["built_at"],"analyzer_version":manifest["analyzerVersion"]});
    let mut saved = super::types::SavedBank {
        data: Some(data),
        version: Some(version),
        checked_at: Some(crate::usage::model::now()),
        error: None,
        provenance: Some(provenance),
    };
    let resource = Resource::load_at(None, &saved);
    saved.data = None;
    Ok((saved, raw, resource))
}
