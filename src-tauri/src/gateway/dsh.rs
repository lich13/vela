//! Profile edits are syntax-tree edits. No YAML tag or authentication script is evaluated.
use super::{provider_protocol::Protocol, ClientId, Gateway, View};
use crate::{
    errors::code,
    storage::{self, AppError, Result},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    str::FromStr,
};
use yaml_edit::{AsYaml, Document, Mapping, Sequence, YamlFile, YamlNode};

pub mod models;
pub mod official;
mod selection;
pub use models::ModelMapping;
pub(in crate::gateway) use selection::{profile_names, watched_status};
pub use selection::{status, ProfileCurrent};
mod batch;
pub mod editor;
#[cfg(test)]
mod model_choice_tests;
#[cfg(test)]
mod official_key_tests;
mod overlays;
#[cfg(test)]
mod saved_route_tests;
#[cfg(test)]
mod shared_profile_tests;
mod snapshot;
pub mod web;
pub use batch::Batch;

const ROUTE: &str = "vela";
const KEY: &str = "VELA_GATEWAY_KEY";
const PI: &str = "llm-pi-ai";
const DEFAULT: &str = "agent-default-model";
const PATCH: &str = "cordis.patch.yml";
const LIMIT: u64 = 2 * 1024 * 1024;
fn error(message: &str) -> AppError {
    AppError::new(code::CONFIG, message)
}
fn conflict_field(field: &str) -> AppError {
    AppError::new(
        code::CONFLICT,
        &format!("DSH {field}已被外部修改，已保留当前文件"),
    )
}
fn conflict() -> AppError {
    AppError::new(code::CONFLICT, "DSH 受管条目已被外部修改，已保留当前文件")
}
fn text(path: &Path) -> Result<Option<String>> {
    storage::read_user_bounded(path, LIMIT)?
        .map(|v| String::from_utf8(v).map_err(|_| error("DSH 配置不是 UTF-8")))
        .transpose()
}
fn data_text(path: &Path) -> Result<Option<String>> {
    storage::read_bounded(path, LIMIT)?
        .map(|v| String::from_utf8(v).map_err(|_| error("DSH 配置不是 UTF-8")))
        .transpose()
}
fn yaml(raw: &str) -> Result<Document> {
    let file =
        YamlFile::from_str(raw).map_err(|_| error("DSH YAML 格式不支持，请手动处理后重试"))?;
    if file.documents().count() != 1 {
        return Err(error("DSH 配置必须是单个 YAML 文档"));
    }
    file.document().ok_or_else(|| error("DSH 配置为空"))
}
/// A profile or home patch to edit, its managed mappings unfolded.
fn patch_file(raw: &str) -> Result<(YamlFile, Sequence)> {
    let file = YamlFile::from_str(&unfold(raw)).map_err(|_| error("DSH YAML 格式不支持"))?;
    if file.documents().count() != 1 {
        return Err(error("DSH 配置必须是单个 YAML 文档"));
    }
    let seq = file
        .document()
        .and_then(|d| d.as_sequence())
        .ok_or_else(|| error("DSH profile patch 必须是 YAML 数组"))?;
    Ok((file, seq))
}
fn credential_file(raw: Option<&str>) -> Result<(YamlFile, Document)> {
    credentials(raw)?;
    let file = YamlFile::from_str(&unfold(raw.unwrap_or("version: 1\nrefs: {}\n")))
        .map_err(|_| error("DSH 凭据 YAML 无效"))?;
    let doc = file.document().ok_or_else(|| error("DSH 凭据文档为空"))?;
    Ok((file, doc))
}
fn sequence(raw: &str) -> Result<Sequence> {
    yaml(raw)?
        .as_sequence()
        .ok_or_else(|| error("DSH profile patch 必须是 YAML 数组"))
}
fn string(node: Option<YamlNode>) -> Option<String> {
    node?.as_scalar().map(|s| s.as_string())
}
/// The mapping under `key`, made if missing. yaml-edit lays a block mapping
/// made inside a flow one out as block text, which no parser reads, so under
/// a flow parent it is made flow. Under a block parent a `{}` gives way to a
/// block mapping, so what is added to it is laid out as block.
fn mapping(parent: &Mapping, key: &str) -> Result<Mapping> {
    let empty = parent
        .get_mapping(key)
        .is_some_and(|map| map.is_flow_style() && map.is_empty());
    if parent.is_flow_style() && !parent.contains_key(key) {
        parent.set(key, Mapping::new_flow());
    } else if !parent.is_flow_style() && (empty || !parent.contains_key(key)) {
        parent.set(key, Mapping::new());
    }
    parent
        .get_mapping(key)
        .ok_or_else(|| error("受管配置必须是普通 YAML 映射，不能是标签或别名"))
}
/// A mapping the gateway edits in a DSH file: in a patch the row it is in,
/// by id and by which of the rows with that id, and the keys that lead to
/// it from there.
#[derive(Clone)]
struct Spot {
    row: Option<(String, usize)>,
    keys: &'static [&'static str],
}
impl Spot {
    /// The mapping that holds this one in `doc`, and its key there.
    fn find(&self, doc: &Document) -> Option<(Mapping, &'static str)> {
        let (key, path) = self.keys.split_last()?;
        let mut map = match &self.row {
            Some((id, nth)) => doc
                .as_sequence()?
                .values()
                .filter_map(|node| node.as_mapping().cloned())
                .filter(|row| string(row.get("id")).as_deref() == Some(id.as_str()))
                .nth(*nth)?,
            None => doc.as_mapping()?,
        };
        for key in path {
            map = map.get_mapping(key)?;
        }
        Some((map, key))
    }
}
/// The mappings the gateway edits in a DSH file: in a patch the configs of
/// its plugins' rows and the providers of the model plugin; in settings the
/// configs of the two model plugins and those providers; in the credentials
/// the references.
fn edited(doc: &Document) -> Vec<Spot> {
    let mut found = vec![];
    if let Some(rows) = doc.as_sequence() {
        let mut seen = BTreeMap::<String, usize>::new();
        for row in rows.values().filter_map(|node| node.as_mapping().cloned()) {
            let id = string(row.get("id")).unwrap_or_default();
            if [PI, DEFAULT, web::WEB, web::WEB_API].contains(&id.as_str()) {
                let nth = seen.entry(id.clone()).or_default();
                let row = Some((id.clone(), *nth));
                *nth += 1;
                if id == PI {
                    found.push(Spot {
                        row: row.clone(),
                        keys: &["config", "providers"],
                    });
                }
                found.push(Spot {
                    row,
                    keys: &["config"],
                });
            }
        }
    } else if doc.as_mapping().is_some() {
        let roots: [&'static [&'static str]; 4] =
            [&[PI, "providers"], &[PI], &[DEFAULT], &["refs"]];
        for keys in roots {
            found.push(Spot { row: None, keys });
        }
    }
    found
}
/// A mapping `unfold` rewrote: where it is, and its text after its key and
/// a comment there, as it was written and as it was rewritten.
struct Unfolded {
    spot: Spot,
    folded: String,
    unfolded: String,
}
/// `raw` with each mapping the gateway edits that is written flow over
/// several lines rewritten as a block mapping. DSH writes a flow mapping that
/// way once it no longer fits on a line. yaml-edit puts an entry it adds to
/// such a mapping, or what is left when it takes one out, at a column DSH's
/// parser rejects, and it cannot move the entries into a block mapping
/// either: it puts their continuation lines at the first column. So the text
/// is rewritten before yaml-edit reads it, and `refold` puts back what the
/// edit then left alone.
fn unfold(raw: &str) -> String {
    unfolded(raw).0
}
fn unfolded(raw: &str) -> (String, Vec<Unfolded>) {
    let mut raw = raw.to_owned();
    let mut done = vec![];
    // Each pass unfolds one mapping; a config and its providers may take two.
    for _ in 0..16 {
        let Some(doc) = YamlFile::from_str(&raw).ok().and_then(|f| f.document()) else {
            break;
        };
        let Some((next, step)) = edited(&doc).into_iter().find_map(|spot| {
            let (parent, key) = spot.find(&doc)?;
            let (next, folded, unfolded) = unfold_one(&raw, &parent, key)?;
            Some((
                next,
                Unfolded {
                    spot,
                    folded,
                    unfolded,
                },
            ))
        }) else {
            break;
        };
        raw = next;
        done.push(step);
    }
    (raw, done)
}
/// `after`, made by editing what `unfold` made of `before`, with each mapping
/// it unfolded and the edit left as it was written in `before` again: only a
/// mapping the gateway changes is laid out anew.
fn refold(before: &str, after: String) -> String {
    let (_, done) = unfolded(before);
    let Some(original) = YamlFile::from_str(before).ok().and_then(|f| f.document()) else {
        return after;
    };
    let mut text = after;
    for step in done.iter().rev() {
        let Some(doc) = YamlFile::from_str(&text).ok().and_then(|f| f.document()) else {
            break;
        };
        let (Some((parent, key)), Some((was, _))) =
            (step.spot.find(&doc), step.spot.find(&original))
        else {
            continue;
        };
        if !equal(parent.get(key), was.get(key)) {
            continue;
        }
        let Some(from) = parent
            .find_entry_by_key(key)
            .and_then(|entry| entry.key_node())
            .and_then(|node| {
                node.as_node()
                    .map(|node| usize::from(node.text_range().end()))
            })
        else {
            continue;
        };
        let Some(at) = text[from..].find(&step.unfolded).map(|i| from + i) else {
            continue;
        };
        // Between the key and the mapping lie its colon and comments alone.
        let head = text[from..at]
            .trim_start()
            .strip_prefix(':')
            .is_some_and(|rest| {
                rest.split('\n').all(|line| {
                    let line = line.trim();
                    line.is_empty() || line.starts_with('#')
                })
            });
        if !head {
            continue;
        }
        let next = format!(
            "{}{}{}",
            &text[..at],
            step.folded,
            &text[at + step.unfolded.len()..]
        );
        if strict(&next) || !strict(&text) {
            text = next;
        }
    }
    text
}
/// The mapping under `key` in `parent` unfolded: the text it makes of `raw`,
/// and the mapping's text after its key and a comment there, as it was and
/// as it is made. A comment between two entries stays with the entry after
/// it, or with the one before it where it is on that entry's line. One on a
/// line of its own after the last entry is left out: yaml-edit puts an entry
/// it adds after such a line at a column DSH's parser rejects.
fn unfold_one(raw: &str, parent: &Mapping, key: &str) -> Option<(String, String, String)> {
    let map = parent.get_mapping(key)?;
    let range = map.as_node()?.text_range();
    let text = &raw[usize::from(range.start())..usize::from(range.end())];
    if parent.is_flow_style() || !map.is_flow_style() || !text.trim_end().contains('\n') {
        return None;
    }
    let start = usize::from(range.start()) + text.find('{')?;
    let end = usize::from(range.start()) + text.rfind('}')? + 1;
    let at = usize::from(
        parent
            .find_entry_by_key(key)?
            .key_node()?
            .as_node()?
            .text_range()
            .start(),
    );
    let column = at - raw[..at].rfind('\n').map_or(0, |i| i + 1);
    let span = |node: YamlNode| {
        let range = node.as_node()?.text_range();
        Some(usize::from(range.start())..usize::from(range.end()))
    };
    // Between entries a flow mapping holds commas, spaces and comments alone:
    // the comment on the line the gap starts on, and those on lines of their own.
    fn comments(gap: &str) -> (Option<&str>, Vec<&str>) {
        let mut lines = gap
            .split('\n')
            .map(|line| line.find('#').map(|i| line[i..].trim_end()));
        let same = lines.next().flatten();
        (same, lines.flatten().collect())
    }
    let mut entries = String::new();
    let mut last = start + 1;
    for entry in map.entries() {
        let key = span(entry.key_node()?)?;
        let (same, mut own) = comments(&raw[last..key.start]);
        match same {
            Some(comment) if !entries.is_empty() => {
                entries.push(' ');
                entries.push_str(comment);
            }
            // One after `{` goes before the first entry.
            Some(comment) => own.insert(0, comment),
            None => {}
        }
        for comment in own {
            entries.push('\n');
            entries.push_str(&" ".repeat(column + 2));
            entries.push_str(comment);
        }
        entries.push('\n');
        entries.push_str(&" ".repeat(column + 2));
        entries.push_str(raw[key.clone()].trim());
        entries.push(':');
        last = key.end;
        if let Some(value) = entry.value_node() {
            let value = span(value)?;
            last = value.end;
            // Indentation inside a flow node carries no meaning beyond
            // being deeper than the key that holds it.
            let mut lines = raw[value].trim().lines();
            entries.push(' ');
            entries.push_str(lines.next().unwrap_or_default());
            let rest: Vec<_> = lines.collect();
            let least = rest
                .iter()
                .filter(|l| !l.trim().is_empty())
                .map(|l| l.len() - l.trim_start().len())
                .min()
                .unwrap_or(0);
            for line in rest {
                entries.push('\n');
                if !line.trim().is_empty() {
                    entries.push_str(&" ".repeat(column + 4));
                    entries.push_str(&line[least..]);
                }
            }
        }
    }
    if entries.is_empty() {
        entries.push_str(" {}");
    } else if let (Some(comment), _) = comments(&raw[last..end - 1]) {
        entries.push(' ');
        entries.push_str(comment);
    }
    // `key:` stays, and so does a comment after it.
    let head = raw[..start].trim_end();
    Some((
        format!("{head}{entries}{}", &raw[end..]),
        raw[head.len()..end].to_owned(),
        entries,
    ))
}
/// Whether a strict YAML parser, as DSH uses, reads `raw`.
fn strict(raw: &str) -> bool {
    saphyr_parser::Parser::new_from_str(raw).all(|event| event.is_ok())
}
/// yaml-edit reads and writes some layouts that DSH's parser rejects. A YAML
/// file DSH could read before a change must stay readable after it.
fn check_written(input: &Input) -> Result<()> {
    let changes = [&input.patch, &input.credentials]
        .into_iter()
        .chain(&input.home_patch)
        .chain(&input.settings);
    for change in changes {
        if change.before.as_deref().is_none_or(strict) && !strict(&change.after) {
            return Err(error("DSH 配置生成结果无效，原文件未修改"));
        }
    }
    Ok(())
}
fn find_row(seq: &Sequence, id: &str) -> Result<Option<(usize, Mapping)>> {
    let mut found = None;
    for (index, node) in seq.values().enumerate() {
        let row = node
            .as_mapping()
            .ok_or_else(|| error("DSH patch 行必须是映射"))?;
        if string(row.get("id")).as_deref() == Some(id) {
            if found.is_some() {
                return Err(error("DSH 同一受管 ID 有多行补丁，请先合并"));
            }
            found = Some((index, row.clone()));
        }
        if row.get_sequence("insert").is_some_and(|s| {
            s.values()
                .any(|n| string(n.get("id")).as_deref() == Some(id))
        }) {
            return Err(error(
                "受管行位于 insert 补丁中，请先将其配置移至独立 ID 补丁",
            ));
        }
    }
    Ok(found)
}
fn row_config(seq: &Sequence, id: &str, inherited: Option<&Mapping>) -> Result<Mapping> {
    let row = find_row(seq, id)?
        .ok_or_else(|| error("缺少 DSH 配置行"))?
        .1;
    if row
        .get("disabled")
        .is_some_and(|n| n.to_bool() != Some(false))
    {
        return Err(error("DSH 受管插件被禁用或使用动态条件，请人工选择"));
    }
    if let Some(inherited) = inherited.filter(|_| !row.contains_key("config")) {
        row.set("config", inherited.clone());
    }
    mapping(&row, "config")
}
fn editable_patch(raw: &str, make_default: bool, more: &[&str]) -> Result<(YamlFile, Sequence)> {
    let (file, seq) = patch_file(raw)?;
    let raw = &file.to_string();
    // yaml-edit cannot append a block mapping to a flow sequence, and appending
    // after a trailing comment can join the new row to that comment. Insert
    // complete rows before the existing block instead, leaving its bytes intact.
    if seq.is_flow_style() && !seq.is_empty() {
        return Err(error("接入前请将 profile patch 展开为多行 YAML 数组"));
    }
    let mut rows = vec![];
    for id in [PI, DEFAULT].into_iter().chain(more.iter().copied()) {
        if (id != DEFAULT || make_default) && find_row(&seq, id)?.is_none() {
            rows.push(format!("- id: {id}"));
        }
    }
    if rows.is_empty() {
        return Ok((file, seq));
    }
    let range = seq.as_node().unwrap().text_range();
    let start = usize::from(range.start());
    let end = if seq.is_empty() {
        usize::from(range.end())
    } else {
        start
    };
    // The rows start at the sequence's column, and so does the row after them.
    let line = &raw[raw[..start].rfind('\n').map_or(0, |i| i + 1)..start];
    let indent = if line.bytes().all(|b| b == b' ') {
        line
    } else {
        ""
    };
    let mut rows = rows.join(&format!("\n{indent}"));
    rows.push('\n');
    if !seq.is_empty() {
        rows.push_str(indent);
    }
    let next = format!("{}{}{}", &raw[..start], rows, &raw[end..]);
    patch_file(&next)
}
fn profile_dir(home: &Path, profile: &str) -> Result<PathBuf> {
    if profile.is_empty()
        || profile.len() > 128
        || !profile
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
        || profile == "."
        || profile == ".."
    {
        return Err(error("DSH profile 名称无效"));
    }
    let path = home.join("profiles").join(profile);
    if !path.is_dir() || !path.join("package.json").is_file() {
        return Err(error(
            "请选择已存在的 DSH profile；旧 config.yaml 请先通过 DSH 升级",
        ));
    }
    if std::fs::symlink_metadata(&path)
        .map_err(storage::io_error)?
        .file_type()
        .is_symlink()
    {
        return Err(error("DSH profile 不能是符号链接"));
    }
    editor::no_symlinks(home, &path)?;
    Ok(path)
}
/// Whether the directory of a profile is no longer there at all. One that is
/// there and cannot be read, or has lost its manifest, is not gone.
fn gone(home: &Path, profile: &str) -> bool {
    std::fs::symlink_metadata(home.join("profiles").join(profile))
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub profiles: Vec<String>,
    pub profile: Option<String>,
    pub revision: String,
    pub models: Vec<String>,
    pub attached: bool,
    pub protocol: Protocol,
    pub model: Option<String>,
    pub make_default: bool,
    pub warning: Option<String>,
    pub current: Option<super::current::Current>,
    pub states: Vec<ProfileCurrent>,
    pub providers: Vec<DiscoveredProvider>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    pub profile: String,
    pub protocol: Protocol,
    pub model: Option<String>,
    pub make_default: bool,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub options: Options,
    pub active: bool,
    #[serde(serialize_with = "snapshot::patch")]
    patch: Change,
    #[serde(serialize_with = "snapshot::environment")]
    environment: Change,
    #[serde(serialize_with = "snapshot::credentials_change")]
    credentials: Change,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(serialize_with = "snapshot::home_patch")]
    home_patch: Option<Change>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(serialize_with = "snapshot::settings")]
    settings: Option<Change>,
    #[serde(default, skip_serializing_if = "web::Tools::untouched")]
    web: web::Tools,
    #[serde(default)]
    profiles: BTreeMap<String, ProfileSnapshot>,
}
#[derive(Clone, Serialize, Deserialize)]
struct ProfileSnapshot {
    options: Options,
    active: bool,
    #[serde(serialize_with = "snapshot::patch")]
    patch: Change,
    #[serde(default, skip_serializing_if = "web::Tools::untouched")]
    web: web::Tools,
}
impl Snapshot {
    fn entries(&self) -> BTreeMap<String, ProfileSnapshot> {
        if self.profiles.is_empty() {
            BTreeMap::from([(
                self.options.profile.clone(),
                ProfileSnapshot {
                    options: self.options.clone(),
                    active: self.active,
                    patch: self.patch.clone(),
                    web: self.web.clone(),
                },
            )])
        } else {
            self.profiles.clone()
        }
    }
    fn for_profile(&self, profile: &str) -> Option<Self> {
        self.entries().get(profile).map(|p| Self {
            options: p.options.clone(),
            active: p.active,
            patch: p.patch.clone(),
            environment: self.environment.clone(),
            credentials: self.credentials.clone(),
            home_patch: self.home_patch.clone(),
            settings: self.settings.clone(),
            web: p.web.clone(),
            profiles: BTreeMap::new(),
        })
    }
    fn active_profiles(&self) -> Vec<Self> {
        self.entries()
            .values()
            .filter(|p| p.active)
            .filter_map(|p| self.for_profile(&p.options.profile))
            .collect()
    }
    /// Whether a profile that is attached no longer holds the route as it was
    /// written there. Which provider its sessions start with is the user's to
    /// choose in DSH, and a profile that is gone left on its own. `None`
    /// where a file cannot be told now.
    pub(super) fn taken(&self, home: &Path) -> Option<bool> {
        let mut taken = false;
        for owned in self.active_profiles() {
            let profile = &owned.options.profile;
            if gone(home, profile) {
                continue;
            }
            match Input::read(home, profile).and_then(|input| check_owned(&owned, &input)) {
                Ok(()) => {}
                Err(error) if error.code == code::CONFLICT => taken = true,
                Err(_) => return None,
            }
        }
        Some(taken)
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct Change {
    before: Option<String>,
    after: String,
}
impl Change {
    fn read(path: &Path) -> Result<Self> {
        let before = text(path)?;
        Ok(Self {
            after: before.clone().unwrap_or_default(),
            before,
        })
    }
}
struct Input {
    dir: PathBuf,
    patch: Change,
    environment: Change,
    credentials: Change,
    home_patch: Option<Change>,
    settings: Option<Change>,
    layers: Vec<(PathBuf, String)>,
    configs: BTreeMap<String, Mapping>,
    names: BTreeMap<String, String>,
    /// What the bundles say of the two plugins behind the web tools.
    web: BTreeMap<String, web::Inherited>,
}
impl Input {
    fn read(home: &Path, profile: &str) -> Result<Self> {
        let dir = profile_dir(home, profile)?;
        let mut input = Self {
            patch: Change::read(&dir.join(PATCH))?,
            environment: Change::read(&home.join(".env"))?,
            credentials: Change::read(&home.join(".credentials.yaml"))?,
            home_patch: text(&home.join(PATCH))?.map(|raw| Change {
                before: Some(raw.clone()),
                after: raw,
            }),
            settings: text(&home.join("settings.yaml"))?.map(|raw| Change {
                before: Some(raw.clone()),
                after: raw,
            }),
            dir,
            layers: vec![],
            configs: BTreeMap::new(),
            names: BTreeMap::new(),
            web: BTreeMap::new(),
        };
        input.layers.push((
            input.dir.join("package.json"),
            text(&input.dir.join("package.json"))?.unwrap_or_default(),
        ));
        let manifest: serde_json::Value = serde_json::from_str(&input.layers[0].1)
            .map_err(|_| error("DSH profile manifest 无效"))?;
        let bundles = manifest
            .pointer("/dsh/profile/bundles")
            .and_then(|v| v.as_array())
            .ok_or_else(|| error("此 DSH profile 布局不支持，请先升级 DSH"))?;
        if bundles.len() > 128 {
            return Err(error("DSH bundle 数量超限"));
        }
        // Where the `dsh` on PATH keeps its packages: looked for once, and
        // only for a bundle that is not in one of the places nearer.
        let mut installed = None;
        for bundle in bundles {
            input.bundle(
                home,
                bundle
                    .as_str()
                    .ok_or_else(|| error("DSH bundle 名称无效"))?,
                &mut installed,
            )?;
        }
        for file in [PATCH, "settings.yaml"] {
            if let Some(raw) = text(&home.join(file))? {
                input.layers.push((home.join(file), raw));
            }
        }
        Ok(input)
    }
    fn bundle(
        &mut self,
        home: &Path,
        name: &str,
        installed: &mut Option<Vec<PathBuf>>,
    ) -> Result<bool> {
        if name.contains("..")
            || name.starts_with('/')
            || name.contains('\\')
            || name.split('/').count() > 2
        {
            return Err(error("DSH bundle 名称不支持"));
        }
        let near = [
            self.dir.join("node_modules"),
            home.join("profiles/node_modules"),
            home.join("node_modules"),
            home.join("runtime/node_modules"),
            home.join("lib/node_modules"),
        ];
        let find = |roots: &[PathBuf]| {
            roots
                .iter()
                .map(|r| r.join(name))
                .find(|p| p.join("package.json").is_file())
        };
        let Some(package) =
            find(&near).or_else(|| find(installed.get_or_insert_with(installed_roots)))
        else {
            return Ok(false);
        };
        let manifest_path = package.join("package.json");
        let raw = text(&manifest_path)?.ok_or_else(|| error("DSH bundle manifest 缺失"))?;
        let manifest: serde_json::Value =
            serde_json::from_str(&raw).map_err(|_| error("DSH bundle manifest 无效"))?;
        self.layers.push((manifest_path, raw));
        let files = manifest
            .pointer("/dsh/bundle/patch")
            .ok_or_else(|| error("DSH bundle patch 未声明"))?;
        let files = if let Some(path) = files.as_str() {
            vec![path]
        } else {
            files
                .as_array()
                .ok_or_else(|| error("DSH bundle patch 不支持"))?
                .iter()
                .map(|v| v.as_str().ok_or_else(|| error("DSH patch 路径无效")))
                .collect::<Result<Vec<_>>>()?
        };
        if files.len() > 64 {
            return Err(error("DSH patch 数量超限"));
        }
        for file in files {
            if Path::new(file).is_absolute()
                || Path::new(file)
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(error("DSH patch 路径越界"));
            }
            let path = package.join(file);
            let raw = text(&path)?.ok_or_else(|| error("DSH bundle patch 缺失"))?;
            self.read_layer(&sequence(&raw)?, 0)?;
            self.layers.push((path, raw));
        }
        Ok(true)
    }
    fn read_layer(&mut self, seq: &Sequence, depth: usize) -> Result<()> {
        if depth > 8 {
            return Err(error("DSH patch 嵌套超限"));
        }
        for node in seq.values() {
            let row = node
                .as_mapping()
                .ok_or_else(|| error("DSH bundle patch 必须是映射"))?;
            if let Some(insert) = row.get_sequence("insert") {
                self.read_layer(&insert, depth + 1)?;
            }
            // Nothing these two say stops an attach: a tool whose plugin
            // cannot be read is left alone.
            if let Some(id) =
                string(row.get("id")).filter(|s| [web::WEB, web::WEB_API].contains(&s.as_str()))
            {
                self.web.entry(id).or_default().layer(row);
            }
            if let Some(id) = string(row.get("id")).filter(|s| [PI, DEFAULT].contains(&s.as_str()))
            {
                if let Some(name) = string(row.get("name")) {
                    if self.names.get(&id).is_some_and(|old| old != &name) {
                        continue;
                    }
                    self.names.insert(id.clone(), name);
                }
                if row
                    .get("disabled")
                    .is_some_and(|v| v.to_bool() != Some(false))
                {
                    return Err(error("DSH 模型插件被禁用或使用动态条件，需人工处理"));
                }
                if row.contains_key("config") {
                    let config = row
                        .get_mapping("config")
                        .ok_or_else(|| error("DSH 模型插件配置含动态标签，无法安全修改"))?;
                    self.configs.insert(id, config);
                } else {
                    self.configs.entry(id).or_default();
                }
            }
        }
        Ok(())
    }
    fn revision(&self) -> String {
        storage::digest(
            format!(
                "{:?}{:?}{:?}{:?}",
                self.patch.before, self.environment.before, self.credentials.before, self.layers
            )
            .as_bytes(),
        )
    }
    /// DSH's directory, which holds the profile's two levels down.
    fn home(&self) -> Result<&Path> {
        self.dir
            .parent()
            .and_then(Path::parent)
            .ok_or_else(conflict)
    }
    fn unchanged_layers(&self) -> Result<()> {
        let home = self.home()?;
        for (name, change) in [(PATCH, &self.home_patch), ("settings.yaml", &self.settings)] {
            if text(&home.join(name))? != change.as_ref().and_then(|c| c.before.clone()) {
                return Err(conflict());
            }
        }
        for (p, raw) in &self.layers {
            if text(p)?.as_deref() != Some(raw) {
                return Err(conflict());
            }
        }
        Ok(())
    }
}
/// The `node_modules` at and above each `dsh` on PATH.
fn installed_roots() -> Vec<PathBuf> {
    let mut roots = vec![];
    if let Some(paths) = std::env::var_os("PATH") {
        for path in std::env::split_paths(&paths) {
            for file in ["dsh", "dsh.cmd"] {
                if let Ok(binary) = std::fs::canonicalize(path.join(file)) {
                    for ancestor in binary.ancestors().take(6) {
                        roots.push(ancestor.join("node_modules"));
                        if ancestor.file_name().is_some_and(|v| v == "node_modules") {
                            roots.push(ancestor.to_owned());
                        }
                    }
                }
            }
        }
    }
    roots
}
fn api(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Responses => "openai-responses",
        Protocol::ChatCompletions => "openai-completions",
        Protocol::Messages => "anthropic-messages",
        Protocol::GeminiNative => "gemini-native",
    }
}
/// Whether a line of `.env`, its end left off, sets the gateway's key.
fn sets_key(line: &str) -> bool {
    let line = line.trim_start();
    line.strip_prefix("export ")
        .unwrap_or(line)
        .split_once('=')
        .is_some_and(|(k, _)| k.trim() == KEY)
}
fn env_value(raw: &str) -> Result<Option<String>> {
    let values: Vec<_> = raw.lines().filter(|l| sets_key(l)).collect();
    if values.len() > 1 {
        return Err(error("DSH .env 包含重复网关引用，请先合并"));
    }
    Ok(values.first().map(|s| s.to_string()))
}
/// `raw` with the gateway key's line set to `line`, or taken out with its end
/// where there is none. One added after a last line with no end has none
/// either, and one taken out that had none takes the end before it along:
/// adding a line and taking it out again gives back the same bytes.
fn env_set(raw: &str, line: Option<&str>) -> Result<String> {
    let old = env_value(raw)?;
    if old.as_deref() == line {
        return Ok(raw.into());
    }
    if let (None, Some(line)) = (old, line) {
        return Ok(if raw.is_empty() || raw.ends_with('\n') {
            format!("{raw}{line}\n")
        } else {
            format!("{raw}\n{line}")
        });
    }
    let mut out = String::with_capacity(raw.len());
    for row in raw.split_inclusive('\n') {
        let body = row
            .strip_suffix('\n')
            .map_or(row, |b| b.strip_suffix('\r').unwrap_or(b));
        if !sets_key(body) {
            out.push_str(row);
        } else if let Some(line) = line {
            out.push_str(line);
            out.push_str(&row[body.len()..]);
        } else if body.len() == row.len() {
            let end = out
                .strip_suffix('\n')
                .map_or(out.len(), |b| b.strip_suffix('\r').unwrap_or(b).len());
            out.truncate(end);
        }
    }
    Ok(out)
}
fn credentials(raw: Option<&str>) -> Result<Document> {
    let doc = yaml(raw.unwrap_or("version: 1\nrefs: {}\n"))?;
    if doc.get("version").and_then(|v| v.to_i64()) != Some(1) || doc.as_mapping().is_none() {
        return Err(error("DSH 凭据文件版本不支持，请通过 DSH 升级"));
    }
    Ok(doc)
}
#[allow(clippy::too_many_arguments)]
fn prepare_shared(
    input: &mut Input,
    mut options: Options,
    token: &str,
    settings: &super::model::Settings,
    models: &[serde_json::Value],
    tools: web::Wanted,
    previous: Option<&Snapshot>,
    shared: Option<&Snapshot>,
    keep_above: bool,
) -> Result<Snapshot> {
    let port = settings.port;
    let set_model = options.model.is_some() || previous.is_none_or(|s| !s.active);
    // The web tools go where the profile's sessions start once this is
    // written: with the route where it is made the default, elsewhere where
    // the default is handed back, and otherwise where the user has them start.
    // A default kept above the profile (`keep_above`) is where they start
    // whatever is made the default in its own patch.
    let follows = (options.make_default && !keep_above)
        || (previous.is_none_or(|s| !(s.active && s.options.make_default))
            && routed(input.home()?, &options.profile)?);
    let tools = tools.of_profile(follows);
    let raw = input.patch.before.clone().unwrap_or_else(|| "[]\n".into());
    // What was written for the web tools is the profile's while it is attached.
    let written = previous
        .filter(|s| s.active)
        .map(|s| s.web.clone())
        .unwrap_or_default();
    let rows = web::rows_needed(&raw, input, tools, &written, port)?;
    let (patch_file, patch) = editable_patch(&raw, options.make_default, &rows)?;
    let config = row_config(&patch, PI, input.configs.get(PI))?;
    let providers = mapping(&config, "providers")?;
    let leftover_route = providers.contains_key(ROUTE) && previous.is_none_or(|s| !s.active);
    if let Some(previous) = previous.filter(|s| s.active) {
        check_owned(previous, input)?;
    }
    if let Some(shared) = shared.filter(|s| s.active) {
        check_shared(shared, input)?;
    }
    let current_model = find_row(&patch, DEFAULT)?
        .and_then(|(_, r)| r.get_mapping("config"))
        .and_then(|c| string(c.get("model")));
    let model = options.model.clone().or_else(|| {
        if previous.is_some_and(|s| s.active) {
            current_model
        } else {
            None
        }
        .or_else(|| {
            input
                .configs
                .get(DEFAULT)
                .and_then(|c| string(c.get("model")))
        })
    });
    let model = model.or_else(|| {
        models
            .first()
            .and_then(|m| m["id"].as_str())
            .map(str::to_owned)
    });
    let model = model.as_deref().filter(|s| !s.is_empty());
    if model.is_some_and(|s| s.len() > 256 || s.chars().any(char::is_control)) {
        return Err(error("DSH 模型 ID 无效"));
    }
    let mut models = models.to_vec();
    for model in &mut models {
        models::normalize(model);
    }
    if let Some(id) = model {
        if !models.iter().any(|m| m["id"] == id) {
            models.push(serde_json::json!({"id":id}));
        }
    }
    if models.is_empty() {
        return Err(error("所选协议没有有效模型，请手动填写明确的模型 ID"));
    }
    let base = if options.protocol == Protocol::Messages {
        format!("http://127.0.0.1:{port}")
    } else {
        format!("http://127.0.0.1:{port}/v1")
    };
    // JSON is a YAML subset; only the new owned route is serialized.
    let mut route_value = serde_json::json!({"displayName":"vela","apiKeyEnv":KEY,"api":api(options.protocol),"baseURL":base,"models":models,
        "streamIdleTimeoutMs": settings.idle_seconds * 1000,
        "websocketConnectTimeoutMs": settings.connect_seconds * 1000,
        "retryPolicy": {"mode":"normal", "maxRetries":0}});
    if options.protocol == Protocol::ChatCompletions {
        route_value["compat"] = serde_json::json!({"maxTokensField":"max_tokens", "requiresReasoningContentOnAssistantMessages":true, "thinkingFormat":"deepseek", "supportsStore":false, "supportsDeveloperRole":false});
    }
    let route = yaml(&route_value.to_string())?
        .as_mapping()
        .ok_or_else(|| error("无法生成 DSH 路由"))?;
    if leftover_route {
        // An attach that was cut off after it wrote the patch leaves the route
        // behind. It is taken over only while it is the route the last
        // snapshot wrote or the one about to be written.
        let existing = providers.get(ROUTE);
        let written = match previous {
            Some(old) if existing.is_some() => {
                equal(existing.clone(), Some(YamlNode::Mapping(route.clone())))
                    || equal(existing, owned_route(&sequence(&old.patch.after)?)?)
            }
            _ => false,
        };
        if !written {
            return Err(error(
                "DSH 已有同名 vela 路由，已保留，请先重命名或撤销原接入",
            ));
        }
    }
    providers.set(ROUTE, route.clone());
    if options.make_default {
        let id = model.ok_or_else(|| error("设为默认时请选择一个明确模型"))?;
        let default = row_config(&patch, DEFAULT, input.configs.get(DEFAULT))?;
        default.set("provider", ROUTE);
        if set_model {
            default.set("model", id);
        }
    } else if let Some(old) = previous.filter(|s| s.active && s.options.make_default) {
        restore_default(
            &patch,
            &sequence(old.patch.before.as_deref().unwrap_or("[]"))?,
            &sequence(&old.patch.after)?,
            input.configs.get(DEFAULT),
        )?;
    }
    let (credential_file, doc) = credential_file(input.credentials.before.as_deref())?;
    let refs = mapping(&doc.as_mapping().unwrap(), "refs")?;
    let line = env_value(input.environment.before.as_deref().unwrap_or(""))?;
    let leftover_key =
        shared.is_none_or(|s| !s.active) && (refs.contains_key(KEY) || line.is_some());
    if leftover_key {
        // A stop that was cut off after it restored the last patch leaves the
        // references behind. They are taken over only while each of them
        // still holds what the last snapshot wrote.
        let written = match shared {
            Some(old) => {
                (line.is_none() || line == env_value(&old.environment.after)?)
                    && (!refs.contains_key(KEY)
                        || equal(refs.get(KEY), reference(Some(&old.credentials.after))?))
            }
            None => false,
        };
        if !written {
            return Err(error("DSH 已有同名凭据引用，已保留，请先人工确认"));
        }
    }
    refs.set(KEY, token);
    let (web, missing) = web::settle(&patch, input, tools, &written, port, &rows)?;
    input.patch.after = refold(&raw, patch_file.to_string());
    let generated = sequence(&input.patch.after)?;
    if !equal(owned_route(&generated)?, owned_route(&patch)?)
        || !missing.is_empty()
        || !web::holds(&generated, &web)
        || (options.make_default
            && find_row(&generated, DEFAULT)?.is_none_or(|(_, row)| {
                row.get_mapping("config").is_none_or(|config| {
                    string(config.get("provider")).as_deref() != Some(ROUTE)
                        || (set_model && string(config.get("model")).as_deref() != model)
                })
            }))
    {
        return Err(error("无法生成有效 DSH 补丁，原文件未修改"));
    }
    input.environment.after = env_set(
        input.environment.before.as_deref().unwrap_or(""),
        Some(&format!("{KEY}={token}")),
    )?;
    input.credentials.after = refold(
        input.credentials.before.as_deref().unwrap_or_default(),
        credential_file.to_string(),
    );
    if set_model {
        options.model = model.map(str::to_owned);
    }
    overlays::prepare(input, &options, &route, shared, keep_above)?;
    check_written(input)?;
    options.model = model.map(str::to_owned);
    let mut result = Snapshot {
        options,
        active: true,
        patch: input.patch.clone(),
        environment: input.environment.clone(),
        credentials: input.credentials.clone(),
        home_patch: input.home_patch.clone(),
        settings: input.settings.clone(),
        web,
        profiles: shared.map(Snapshot::entries).unwrap_or_default(),
    };
    // A route taken over keeps the state from before it was first written.
    if let Some(old) = previous.filter(|s| s.active || leftover_route) {
        result.patch.before.clone_from(&old.patch.before);
    }
    if let Some(old) = shared.filter(|s| s.active) {
        for (next, original) in [
            (&mut result.home_patch, &old.home_patch),
            (&mut result.settings, &old.settings),
        ] {
            if let (Some(next), Some(original)) = (next, original) {
                next.before.clone_from(&original.before);
            }
        }
    }
    // References taken over keep the state from before the first attach.
    if let Some(old) = shared.filter(|s| s.active || leftover_key) {
        result
            .environment
            .before
            .clone_from(&old.environment.before);
        result
            .credentials
            .before
            .clone_from(&old.credentials.before);
    }
    result.profiles.insert(
        result.options.profile.clone(),
        ProfileSnapshot {
            options: result.options.clone(),
            active: true,
            patch: result.patch.clone(),
            web: result.web.clone(),
        },
    );
    Ok(result)
}
/// Whether a profile's sessions start with the gateway's route: what the last
/// of its layers to name a default says, or what DSH ships with where none
/// does. Only then are the web tools the gateway's to take, and both what is
/// written for them and whether that is out of date go by this.
fn routed(home: &Path, profile: &str) -> Result<bool> {
    let (input, ..) = selection::effective(home, profile)?;
    Ok(selection::default_provider(&input).as_deref() == Some(ROUTE))
}
fn owned_route(seq: &Sequence) -> Result<Option<YamlNode>> {
    Ok(find_row(seq, PI)?
        .and_then(|(_, r)| r.get_mapping("config"))
        .and_then(|c| c.get_mapping("providers"))
        .and_then(|p| p.get(ROUTE)))
}
fn scalar_equal(a: &yaml_edit::Scalar, b: &yaml_edit::Scalar) -> bool {
    if !a.is_quoted() && !b.is_quoted() {
        let sa = a.as_string();
        let sb = b.as_string();
        if let (Ok(x), Ok(y)) = (sa.trim().parse::<i64>(), sb.trim().parse::<i64>()) {
            return x == y;
        }
        if let (Ok(x), Ok(y)) = (sa.trim().parse::<f64>(), sb.trim().parse::<f64>()) {
            return x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan());
        }
    }
    false
}
fn equal(a: Option<YamlNode>, b: Option<YamlNode>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            // Projection stores maps as JSON; key order must not change ownership.
            if let (Some(a), Some(b)) = (a.as_mapping(), b.as_mapping()) {
                a.iter().count() == b.iter().count()
                    && a.iter().all(|(key, value)| {
                        let matched = b.get(&key).or_else(|| {
                            b.entries()
                                .find(|e| {
                                    e.key_node()
                                        .is_some_and(|bk| equal(Some(key.clone()), Some(bk)))
                                })
                                .and_then(|e| e.value_node())
                        });
                        equal(Some(value), matched)
                    })
            } else if let (Some(a), Some(b)) = (a.as_sequence(), b.as_sequence()) {
                a.values().count() == b.values().count()
                    && a.values()
                        .zip(b.values())
                        .all(|(a, b)| equal(Some(a), Some(b)))
            } else if a.yaml_eq(&b) {
                true
            } else if let (Some(sa), Some(sb)) = (a.as_scalar(), b.as_scalar()) {
                scalar_equal(sa, sb)
            } else {
                false
            }
        }
        (None, None) => true,
        _ => false,
    }
}
fn check_route(current: Option<YamlNode>, applied: Option<YamlNode>) -> Result<()> {
    if equal(current.clone(), applied.clone()) {
        return Ok(());
    }
    if current.is_none() {
        return Err(AppError::new(
            code::CONFLICT,
            "DSH 受管路由已被移除，已保留当前文件",
        ));
    }
    for (key, category) in [
        ("baseURL", "网关地址"),
        ("api", "网关协议"),
        ("apiKeyEnv", "网关凭据引用"),
        ("apiKey", "网关凭据"),
        ("models", "受管模型目录"),
    ] {
        let field = |node: &Option<YamlNode>| {
            node.as_ref()
                .and_then(|n| n.as_mapping())
                .and_then(|m| m.get(key))
        };
        if !equal(field(&current), field(&applied)) {
            return Err(conflict_field(category));
        }
    }
    Ok(())
}
fn reference(raw: Option<&str>) -> Result<Option<YamlNode>> {
    Ok(credentials(raw)?
        .get_mapping("refs")
        .and_then(|r| r.get(KEY)))
}
fn check_owned(snapshot: &Snapshot, input: &Input) -> Result<()> {
    let raw = input.patch.before.as_deref().unwrap_or("[]");
    editor::protected_patch(snapshot, raw, false)?;
    check_shared(snapshot, input)
}
fn check_shared(snapshot: &Snapshot, input: &Input) -> Result<()> {
    overlays::check(snapshot, input)?;
    if env_value(input.environment.before.as_deref().unwrap_or(""))?
        != env_value(&snapshot.environment.after)?
    {
        return Err(conflict_field("网关环境凭据"));
    }
    if !equal(
        reference(input.credentials.before.as_deref())?,
        reference(Some(&snapshot.credentials.after))?,
    ) {
        return Err(conflict_field("网关凭据引用"));
    }
    Ok(())
}
fn restore_field(map: &Mapping, key: &str, original: Option<YamlNode>) {
    if let Some(value) = original {
        map.set(key, value);
    } else {
        map.remove(key);
    }
}
/// The config a stop puts a default's provider back from, where the row
/// still names the route: the one the row held before the profile was
/// attached, or with none there the one the bundles give the plugin.
fn restored_default(before: &Sequence, inherited: Option<&Mapping>) -> Result<Option<Mapping>> {
    let held = find_row(before, DEFAULT)?.and_then(|(_, row)| row.get_mapping("config"));
    Ok(held.or_else(|| inherited.cloned()))
}
fn restore_default(
    current: &Sequence,
    before: &Sequence,
    after: &Sequence,
    inherited: Option<&Mapping>,
) -> Result<()> {
    // A row DSH took out holds nothing of the gateway's to put back: the
    // default left to stand is the one a layer above names.
    let Some((index, row)) = find_row(current, DEFAULT)? else {
        return Ok(());
    };
    // Nor does one the user has pointed elsewhere, or left naming no provider
    // at all: it is theirs, model and all. Only a row that still names the
    // route is the gateway's to put back.
    if row
        .get_mapping("config")
        .is_none_or(|config| string(config.get("provider")).as_deref() != Some(ROUTE))
    {
        return Ok(());
    }
    let old = find_row(before, DEFAULT)?;
    let preserve_effort = row
        .get_mapping("config")
        .is_some_and(|c| c.contains_key("reasoningEffort"));
    if old.is_none()
        && !preserve_effort
        && find_row(after, DEFAULT)?.is_some_and(|(_, r)| {
            equal(
                Some(YamlNode::Mapping(r)),
                Some(YamlNode::Mapping(row.clone())),
            )
        })
    {
        current.remove(index);
        return Ok(());
    }
    let config = mapping(&row, "config")?;
    let original = old.as_ref().and_then(|(_, r)| r.get_mapping("config"));
    if original.is_none()
        && !preserve_effort
        && find_row(after, DEFAULT)?
            .and_then(|(_, r)| r.get_mapping("config"))
            .is_some_and(|c| {
                equal(
                    Some(YamlNode::Mapping(c)),
                    Some(YamlNode::Mapping(config.clone())),
                )
            })
    {
        row.remove("config");
        return Ok(());
    }
    let restored = restored_default(before, inherited)?;
    if restored
        .as_ref()
        .is_none_or(|config| !config.contains_key("provider"))
    {
        // There is no provider to put back, and a config that names none is
        // one DSH cannot start a session with. A row the gateway made goes
        // as it came, whatever was added to it since: with no row sessions
        // start with what DSH ships. A row that was there holds again what
        // it held before in the two fields that are the gateway's, and with
        // no config before it has none again.
        if old.is_none() {
            current.remove(index);
        } else if let Some(original) = &original {
            for key in ["provider", "model"] {
                restore_field(&config, key, original.get(key));
            }
        } else {
            row.remove("config");
        }
        return Ok(());
    }
    for key in ["provider", "model"] {
        let applied = find_row(after, DEFAULT)?
            .and_then(|(_, r)| r.get_mapping("config"))
            .and_then(|c| c.get(key));
        if key == "provider" || equal(config.get(key), applied) {
            restore_field(&config, key, restored.as_ref().and_then(|c| c.get(key)));
        }
    }
    Ok(())
}
fn restore(snapshot: &Snapshot, input: &mut Input) -> Result<()> {
    check_owned(snapshot, input)?;
    let (patch_file, current) = patch_file(input.patch.before.as_deref().unwrap_or("[]"))?;
    let before = sequence(snapshot.patch.before.as_deref().unwrap_or("[]"))?;
    let after = sequence(&snapshot.patch.after)?;
    let (index, row) = find_row(&current, PI)?.ok_or_else(conflict)?;
    let old = find_row(&before, PI)?;
    if old.is_none()
        && find_row(&after, PI)?.is_some_and(|(_, r)| {
            equal(
                Some(YamlNode::Mapping(r)),
                Some(YamlNode::Mapping(row.clone())),
            )
        })
    {
        current.remove(index);
    } else {
        let providers = mapping(&mapping(&row, "config")?, "providers")?;
        restore_field(&providers, ROUTE, owned_route(&before)?);
    }
    // A profile that left under a layer above it still holds the default as
    // the gateway set it: that goes with the route, like one still kept.
    let set = find_row(&after, DEFAULT)?
        .and_then(|(_, row)| row.get_mapping("config"))
        .is_some_and(|config| string(config.get("provider")).as_deref() == Some(ROUTE));
    if snapshot.options.make_default || set {
        restore_default(&current, &before, &after, input.configs.get(DEFAULT))?;
    }
    web::settle(
        &current,
        input,
        web::Wanted::default(),
        &snapshot.web,
        0,
        &[],
    )?;
    input.patch.after = refold(
        input.patch.before.as_deref().unwrap_or("[]"),
        patch_text(&patch_file, &current)?,
    );
    restore_environment(snapshot, &mut input.environment)?;
    restore_reference(snapshot, &mut input.credentials)?;
    overlays::restore(snapshot, input)?;
    check_written(input)
}
fn restore_environment(snapshot: &Snapshot, file: &mut Change) -> Result<()> {
    file.after = env_set(
        file.before.as_deref().unwrap_or(""),
        env_value(snapshot.environment.before.as_deref().unwrap_or(""))?.as_deref(),
    )?;
    Ok(())
}
fn restore_reference(snapshot: &Snapshot, file: &mut Change) -> Result<()> {
    let (credential_file, doc) = credential_file(file.before.as_deref())?;
    let refs = mapping(&doc.as_mapping().unwrap(), "refs")?;
    restore_field(
        &refs,
        KEY,
        reference(snapshot.credentials.before.as_deref())?,
    );
    file.after = refold(
        file.before.as_deref().unwrap_or_default(),
        credential_file.to_string(),
    );
    Ok(())
}
/// The files the profiles share with what the gateway wrote into them taken
/// back, where no profile is left to do it with. What no longer stands as
/// written is the user's, and is left as it is.
fn restored_shared(home: &Path, snapshot: &Snapshot) -> Result<Vec<(PathBuf, Change)>> {
    let mut files = vec![];
    let path = home.join(".env");
    let mut environment = Change::read(&path)?;
    let held = env_value(environment.before.as_deref().unwrap_or(""))?;
    if held.is_some() && held == env_value(&snapshot.environment.after)? {
        restore_environment(snapshot, &mut environment)?;
        files.push((path, environment));
    }
    let path = home.join(".credentials.yaml");
    let mut credentials = Change::read(&path)?;
    let held = reference(credentials.before.as_deref())?;
    if held.is_some() && equal(held, reference(Some(&snapshot.credentials.after))?) {
        restore_reference(snapshot, &mut credentials)?;
        files.push((path, credentials));
    }
    files.extend(overlays::restored(home, snapshot)?);
    Ok(files)
}
/// The text of an edited patch. One left with no rows is written `[]`.
fn patch_text(file: &YamlFile, seq: &Sequence) -> Result<String> {
    let mut raw = file.to_string();
    if seq.is_empty() {
        raw.insert_str(
            usize::from(seq.as_node().unwrap().text_range().start()),
            "[]\n",
        );
    }
    sequence(&raw)?;
    Ok(raw)
}
/// Gives up the profiles whose directories are gone: nothing is left of one to
/// put back, or to attach again. With the last that was attached goes what
/// the gateway wrote into the files the profiles share. Returns the revision
/// the store was saved at, where any profile was given up.
fn settle_gone(
    data: &Path,
    home: &Path,
    store: &mut super::model::Store,
    expected: &str,
) -> Result<Option<String>> {
    let Some(before) = store.dsh.take() else {
        return Ok(None);
    };
    let mut profiles = before.entries();
    let count = profiles.len();
    profiles.retain(|name, _| !gone(home, name));
    if profiles.len() == count {
        store.dsh = Some(before);
        return Ok(None);
    }
    let active = profiles.values().any(|p| p.active);
    let shared = if before.active && !active {
        restored_shared(home, &before)?
    } else {
        vec![]
    };
    let first = profiles.values().find(|p| p.active);
    if let Some(first) = first.or_else(|| profiles.values().next()).cloned() {
        let mut dsh = before;
        if !profiles.contains_key(&dsh.options.profile) {
            dsh.options = first.options;
            dsh.patch = first.patch;
            dsh.web = first.web;
        }
        dsh.active = active;
        dsh.profiles = profiles;
        store.dsh = Some(dsh);
    } else if let Some(resume) = store.resume.as_mut() {
        // Nothing is left to come back attached.
        resume.desired = false;
    }
    transact(data, home, BTreeMap::new(), shared, store, expected).map(Some)
}
/// A change that was cut off after it rewrote a profile's patch and before it
/// saved the store leaves that profile recorded as attached. A profile whose
/// patch no longer holds the owned route counts as detached. Returns whether
/// any profile was marked.
fn settle_detached(home: &Path, store: &mut super::model::Store) -> Result<bool> {
    let Some(dsh) = store.dsh.as_mut() else {
        return Ok(false);
    };
    let mut profiles = dsh.entries();
    let mut changed = false;
    for profile in profiles.values_mut().filter(|p| p.active) {
        let raw = text(&profile_dir(home, &profile.options.profile)?.join(PATCH))?;
        if owned_route(&sequence(raw.as_deref().unwrap_or("[]"))?)?.is_none() {
            // A route the user took out by hand leaves the web tools behind,
            // still sent to the gateway: they go with it. Where the plugins
            // cannot be read or changed now, they are left as they are: the
            // gateway still stops, as it did before the tools were taken.
            let _ = release_web(home, profile);
            profile.active = false;
            profile.web = Default::default();
            if dsh.options.profile == profile.options.profile {
                dsh.web = Default::default();
            }
            changed = true;
        }
    }
    if changed {
        dsh.active = profiles.values().any(|p| p.active);
        dsh.profiles = profiles;
    }
    Ok(changed)
}
/// Follows the default the user chooses in DSH itself. An attached profile
/// the gateway keeps the default of, whose sessions now start elsewhere while
/// the route stands as written, has left by the user's choice: its default is
/// no longer kept, neither put back nor set again, the route stays for them
/// to choose, and the web tools go back to where they were sent before. One
/// whose sessions start with the route again has its default kept from then
/// on. A profile that cannot be read, or whose route was changed by hand, is
/// left to whatever asked, which says what is wrong with it. Returns whether
/// any profile was marked.
fn settle_away(home: &Path, store: &mut super::model::Store) -> bool {
    let Some(dsh) = store.dsh.as_mut() else {
        return false;
    };
    let mut profiles = dsh.entries();
    let mut changed = false;
    for profile in profiles.values_mut().filter(|p| p.active) {
        let name = profile.options.profile.clone();
        let Ok((input, ..)) = selection::effective(home, &name) else {
            continue;
        };
        let routed = selection::default_provider(&input).as_deref() == Some(ROUTE);
        if profile.options.make_default == routed {
            continue;
        }
        if dsh
            .for_profile(&name)
            .is_none_or(|owned| check_owned(&owned, &input).is_err())
        {
            continue;
        }
        if routed {
            // The default as DSH wrote it is the one kept from here, and put
            // back on leaving. Nothing else of the patch is taken for the
            // gateway's: what the user added while away stays theirs.
            let raw = input.patch.before.as_deref().unwrap_or("[]");
            let Ok(after) = snapshot::chosen_again(&profile.patch.after, raw) else {
                continue;
            };
            profile.patch.after = after;
        } else if let Ok(web) = release_web(home, profile) {
            // Where the plugins cannot be read or changed now, the tools stay
            // as they are until the profile is next brought up to date:
            // `web::due` still finds them out of place.
            profile.web = web;
        }
        profile.options.make_default = routed;
        if dsh.options.profile == name {
            dsh.options.make_default = routed;
            dsh.web.clone_from(&profile.web);
            dsh.patch.after.clone_from(&profile.patch.after);
        }
        changed = true;
    }
    if changed {
        dsh.profiles = profiles;
    }
    changed
}
/// Follows the default the user chose in DSH while a profile was not
/// attached. One given back with its default, to be attached with it again,
/// whose row now names a provider that is neither the route nor the one the
/// stop put back there, was pointed there by the user since: its default is
/// theirs from here, and the profile comes back attached without it. So was
/// every profile where a file above them names such a provider. A row
/// taken out, as DSH does for the provider it ships with, is what a stop
/// leaves of a row the gateway made, and is not told from it. Returns whether
/// any profile was marked.
fn settle_chosen(home: &Path, store: &mut super::model::Store) -> bool {
    let Some(dsh) = store.dsh.as_mut() else {
        return false;
    };
    let mut profiles = dsh.entries();
    let mut changed = false;
    let kept = |p: &&mut ProfileSnapshot| !p.active && p.options.make_default;
    for profile in profiles.values_mut().filter(kept) {
        if !chosen(home, dsh, profile).unwrap_or(false) {
            continue;
        }
        profile.options.make_default = false;
        if dsh.options.profile == profile.options.profile {
            dsh.options.make_default = false;
        }
        changed = true;
    }
    if changed {
        dsh.profiles = profiles;
    }
    changed
}
/// Whether the default of a profile that is not attached names a provider
/// the user chose since the profile was given back: in the profile's own
/// row, or in the file above the profiles that names the default of them
/// all, which `shared` kept as it was before the gateway.
fn chosen(home: &Path, shared: &Snapshot, profile: &ProfileSnapshot) -> Result<bool> {
    if let Some((Some(named), before)) = overlays::default_above(home, Some(shared))? {
        if named != ROUTE && Some(&named) != before.as_ref() {
            return Ok(true);
        }
    }
    let input = Input::read(home, &profile.options.profile)?;
    let named = find_row(
        &sequence(input.patch.before.as_deref().unwrap_or("[]"))?,
        DEFAULT,
    )?
    .and_then(|(_, row)| row.get_mapping("config"))
    .and_then(|config| string(config.get("provider")));
    let before = sequence(profile.patch.before.as_deref().unwrap_or("[]"))?;
    let restored = restored_default(&before, input.configs.get(DEFAULT))?
        .and_then(|config| string(config.get("provider")));
    Ok(named.is_some_and(|named| named != ROUTE && Some(&named) != restored.as_ref()))
}
/// Whether a profile's default is the user's own as its files stand: the
/// sessions of an attached one start elsewhere than with the route, and one
/// that is not attached was given back without its default, or had it chosen
/// since.
fn left(home: &Path, shared: &Snapshot, profile: &ProfileSnapshot) -> bool {
    if profile.active {
        // One that cannot be read is taken to stand as it was left.
        routed(home, &profile.options.profile).map_or(!profile.options.make_default, |r| !r)
    } else {
        !profile.options.make_default || chosen(home, shared, profile).unwrap_or(false)
    }
}
/// Follows what the user chose in DSH of each profile's default, attached
/// (`settle_away`) or not (`settle_chosen`). Returns whether any profile was
/// marked.
fn settle_choices(home: &Path, store: &mut super::model::Store) -> bool {
    settle_away(home, store) | settle_chosen(home, store)
}
/// Takes back the web tools' settings in a profile's patch that still hold
/// what was written, and changes nothing else of it. Returns how the tools
/// stand after.
fn release_web(home: &Path, profile: &ProfileSnapshot) -> Result<web::Tools> {
    settle_web(home, profile, web::Wanted::default(), 0)
}
/// Brings the web tools' settings in a profile's patch to `wanted`, and
/// changes nothing else of it: the route stays as it stands, and so does the
/// default every layer names. Returns how the tools stand after.
fn settle_web(
    home: &Path,
    profile: &ProfileSnapshot,
    wanted: web::Wanted,
    port: u16,
) -> Result<web::Tools> {
    if wanted == web::Wanted::default() && profile.web.untouched() {
        return Ok(Default::default());
    }
    let input = Input::read(home, &profile.options.profile)?;
    let Some(raw) = input.patch.before.as_deref() else {
        return Ok(Default::default());
    };
    let rows = web::rows_needed(raw, &input, wanted, &profile.web, port)?;
    let (file, seq) = if rows.is_empty() {
        patch_file(raw)?
    } else {
        editable_patch(raw, false, &rows)?
    };
    let (tools, missing) = web::settle(&seq, &input, wanted, &profile.web, port, &rows)?;
    let after = refold(raw, patch_text(&file, &seq)?);
    if !missing.is_empty() || !web::holds(&sequence(&after)?, &tools) {
        return Err(error("无法生成有效 DSH 补丁，原文件未修改"));
    }
    if after == raw {
        return Ok(tools);
    }
    if strict(raw) && !strict(&after) {
        return Err(error("DSH 配置生成结果无效，原文件未修改"));
    }
    let path = input.dir.join(PATCH);
    editor::no_symlinks(home, &path)?;
    storage::atomic_write_user(
        &path,
        after.as_bytes(),
        Some(&storage::revision(Some(raw.as_bytes()))),
    )?;
    Ok(tools)
}
/// Sends the web tools of each attached profile where its sessions start, as
/// the poll finds them: to the gateway where they start with the route and a
/// provider takes the tool, and back where they were sent before otherwise.
/// Only the tools' own settings are written, one profile at a time. The route
/// and the default of every layer stay as they stand: what the user changed
/// of them by hand is not written over from here, only by what they ask for.
/// A profile that cannot be written holds up none of the others. Returns
/// whether any profile was settled, and what the first one refused said.
fn settle_tools(home: &Path, store: &mut super::model::Store) -> (bool, Result<()>) {
    let taken = web::wanted(store);
    let port = store.settings.port;
    let mut refused = Ok(());
    let Some(dsh) = store.dsh.as_mut() else {
        return (false, refused);
    };
    let mut profiles = dsh.entries();
    let mut changed = false;
    for profile in profiles.values_mut().filter(|p| p.active) {
        let Some(wanted) = web::due(taken, profile, home) else {
            continue;
        };
        let name = profile.options.profile.clone();
        let settled = dsh
            .for_profile(&name)
            .ok_or_else(conflict)
            .and_then(|owned| check_owned(&owned, &Input::read(home, &name)?))
            .and_then(|()| settle_web(home, profile, wanted, port));
        match settled {
            Ok(web) => {
                profile.web = web;
                if dsh.options.profile == name {
                    dsh.web.clone_from(&profile.web);
                }
                changed = true;
            }
            Err(error) => refused = refused.and(Err(error)),
        }
    }
    if changed {
        dsh.profiles = profiles;
    }
    (changed, refused)
}
/// The files one DSH change rewrites together. Nothing is persisted about the
/// transaction itself: a failed write puts the already written files back.
struct Transaction {
    home: PathBuf,
    patches: BTreeMap<String, Change>,
    /// The files the profiles share.
    shared: Vec<(PathBuf, Change)>,
    store: Change,
}
impl Transaction {
    fn files(&self, data: &Path) -> Result<Vec<(PathBuf, &Change)>> {
        let mut files = vec![];
        for (profile, change) in &self.patches {
            files.push((profile_dir(&self.home, profile)?.join(PATCH), change));
        }
        files.extend(
            self.shared
                .iter()
                .map(|(path, change)| (path.clone(), change)),
        );
        files.push((data.join("gateway.json"), &self.store));
        for (path, _) in &files {
            editor::no_symlinks(&self.home, path)?;
        }
        Ok(files)
    }
    fn write(&self, data: &Path) -> Result<()> {
        let files = self.files(data)?;
        let store_path = data.join("gateway.json");
        let read_entry = |path: &Path| {
            if path == store_path {
                data_text(path)
            } else {
                text(path)
            }
        };
        for (path, change) in &files {
            let current = read_entry(path)?;
            if current != change.before && current.as_deref() != Some(&change.after) {
                return Err(conflict());
            }
        }
        for (path, change) in files {
            let current = read_entry(&path)?;
            if current != change.before && current.as_deref() != Some(&change.after) {
                return Err(conflict());
            }
            if current.as_deref() != Some(change.after.as_str()) {
                let expected = storage::revision(current.as_deref().map(str::as_bytes));
                if path == store_path {
                    storage::atomic_write(&path, change.after.as_bytes(), Some(&expected))?;
                } else {
                    storage::atomic_write_user(&path, change.after.as_bytes(), Some(&expected))?;
                }
            }
        }
        Ok(())
    }
    /// Puts back the files this change already wrote. A file that no longer
    /// holds what was written was changed externally and is left alone.
    fn restore(&self, data: &Path) -> Result<()> {
        let store_path = data.join("gateway.json");
        for (path, change) in self.files(data)?.into_iter().rev() {
            let current = if path == store_path {
                data_text(&path)?
            } else {
                text(&path)?
            };
            if current.as_deref() != Some(change.after.as_str()) || current == change.before {
                continue;
            }
            if let Some(raw) = change.before.as_deref() {
                let expected = storage::revision(current.as_deref().map(str::as_bytes));
                if path == store_path {
                    storage::atomic_write(&path, raw.as_bytes(), Some(&expected))?;
                } else {
                    storage::atomic_write_user(&path, raw.as_bytes(), Some(&expected))?;
                }
            } else if path == store_path {
                std::fs::remove_file(&path).map_err(storage::io_error)?;
                storage::sync_parent(&path)?;
            } else {
                storage::remove_user_file(&path)?;
            }
        }
        Ok(())
    }
}
fn commit(
    data: &Path,
    home: &Path,
    input: &Input,
    store: &super::model::Store,
    expected: &str,
) -> Result<String> {
    commit_patches(data, home, input, store, expected, BTreeMap::new())
}
fn commit_patches(
    data: &Path,
    home: &Path,
    input: &Input,
    store: &super::model::Store,
    expected: &str,
    mut patches: BTreeMap<String, Change>,
) -> Result<String> {
    input.unchanged_layers()?;
    let profile = input.dir.file_name().unwrap().to_string_lossy();
    patches.insert(profile.into_owned(), input.patch.clone());
    let mut shared = vec![
        (home.join(".env"), input.environment.clone()),
        (home.join(".credentials.yaml"), input.credentials.clone()),
    ];
    for (file, change) in [
        (PATCH, &input.home_patch),
        ("settings.yaml", &input.settings),
    ] {
        shared.extend(change.clone().map(|change| (home.join(file), change)));
    }
    transact(data, home, patches, shared, store, expected)
}
/// Writes the profiles' patches, the files they share and the store together,
/// or none of them. Returns the store's revision.
fn transact(
    data: &Path,
    home: &Path,
    patches: BTreeMap<String, Change>,
    shared: Vec<(PathBuf, Change)>,
    store: &super::model::Store,
    expected: &str,
) -> Result<String> {
    let before = data_text(&data.join("gateway.json"))?;
    if storage::revision(before.as_deref().map(str::as_bytes)) != expected {
        return Err(conflict());
    }
    let after = serde_json::to_string_pretty(store).map_err(|_| error("无法生成 DSH 接入事务"))?;
    let tx = Transaction {
        home: home.to_owned(),
        patches,
        shared,
        store: Change {
            before,
            after: after.clone(),
        },
    };
    if tx
        .files(data)?
        .iter()
        .any(|(_, change)| change.after.len() as u64 > LIMIT)
    {
        return Err(error("DSH 配置超过大小限制"));
    }
    if let Err(failure) = tx.write(data) {
        if tx.restore(data).is_err() {
            return Err(error(
                "DSH 写入失败且部分文件无法还原；已保留外部修改，请检查 DSH 配置后重试",
            ));
        }
        return Err(failure);
    }
    Ok(storage::digest(after.as_bytes()))
}

/// Save mapping and all active profile catalogs together.
pub(super) fn commit_mapping(
    data: &Path,
    home: &Path,
    store: &mut super::model::Store,
    expected: &str,
) -> Result<String> {
    // A profile that left by the user's choice is brought up to date as it
    // stands, and stops none of the others.
    settle_away(home, store);
    let Some(snapshot) = store.dsh.clone().filter(|s| s.active) else {
        return store.persist(&data.join("gateway.json"), expected);
    };
    let models = models::for_store(store);
    let tools = web::wanted(store);
    let mut inputs = vec![];
    let mut merged = snapshot.clone();
    for profile in snapshot.active_profiles() {
        if gone(home, &profile.options.profile) {
            continue;
        }
        let mut input = Input::read(home, &profile.options.profile)?;
        let mut options = profile.options.clone();
        options.model = None;
        let prepared = prepare_shared(
            &mut input,
            options,
            &store.local_token,
            &store.settings,
            &models,
            tools,
            Some(&profile),
            Some(&snapshot),
            false,
        )?;
        input.unchanged_layers()?;
        if let Some(profile) = prepared.profiles.get(&prepared.options.profile) {
            merged
                .profiles
                .insert(prepared.options.profile.clone(), profile.clone());
        }
        if prepared.options.profile == merged.options.profile {
            merged.patch = prepared.patch;
            merged.options = prepared.options;
            merged.web = prepared.web;
        }
        merged.home_patch = prepared.home_patch;
        merged.settings = prepared.settings;
        inputs.push(input);
    }
    let Some(first) = inputs.first() else {
        return store.persist(&data.join("gateway.json"), expected);
    };
    let patches = inputs
        .iter()
        .skip(1)
        .map(|i| {
            (
                i.dir.file_name().unwrap().to_string_lossy().into_owned(),
                i.patch.clone(),
            )
        })
        .collect();
    store.dsh = Some(merged);
    commit_patches(data, home, first, store, expected, patches)
}

impl Gateway {
    pub fn preview_dsh(&self, home: &Path, profile: Option<&str>) -> Result<Preview> {
        let mut profiles = selection::profiles(home)?;
        profiles.sort_by_key(|p| (p != "desktop", p.clone()));
        let profile = profile
            .filter(|p| profiles.iter().any(|item| item == p))
            .or_else(|| profiles.first().map(String::as_str));
        // One that cannot be read is told of among the providers found, and
        // another can be picked in its place.
        let input = profile.and_then(|p| Input::read(home, p).ok());
        let store = self.0.inner.lock().store.clone();
        let snapshot = store
            .dsh
            .as_ref()
            .and_then(|s| profile.and_then(|p| s.for_profile(p)));
        let port = self.0.registry.listener.view().port;
        let current = profile.map(|profile| {
            selection::profile_current(home, profile, &store, &[port], &|name| {
                std::env::var(name).ok()
            })
        });
        let official = models::for_store(&store);
        Ok(Preview {
            revision: input.as_ref().map(Input::revision).unwrap_or_default(),
            profile: profile.map(str::to_owned),
            profiles: profiles.clone(),
            models: official
                .iter()
                .filter_map(|m| m["id"].as_str().map(str::to_owned))
                .collect(),
            providers: discover(home, profile.unwrap_or("desktop"), &store, port)?
                .into_iter()
                .map(|(view, _)| view)
                .collect(),
            attached: snapshot.as_ref().is_some_and(|s| s.active),
            protocol: Protocol::ChatCompletions,
            model: current
                .as_ref()
                .and_then(|c| c.model.clone())
                .filter(|id| {
                    snapshot.as_ref().is_some_and(|s| s.active)
                        || official.iter().any(|m| m["id"] == *id)
                })
                .or_else(|| snapshot.as_ref().and_then(|s| s.options.model.clone()))
                .or_else(|| {
                    official
                        .first()
                        .and_then(|m| m["id"].as_str())
                        .map(str::to_owned)
                }),
            make_default: snapshot.as_ref().is_none_or(|s| s.options.make_default),
            current: current.clone(),
            states: status(home, &store, &[port], &|name| std::env::var(name).ok()).1,
            warning: if home.join("config.yaml").is_file() && !home.join("profiles").is_dir() {
                Some("仅发现旧 config.yaml，请先通过 DSH 升级；不会自动迁移".into())
            } else {
                current.and_then(|c| c.warning)
            },
        })
    }
    /// Attaches `options.profile` as `options` says. With `keep_above` a
    /// default the files above the profiles name is left as it stands
    /// (`overlays::prepare`).
    async fn attach_dsh_locked(
        &self,
        home: &Path,
        mut options: Options,
        expected: &str,
        preview: Option<&str>,
        import: Import,
        keep_above: bool,
    ) -> Result<View> {
        models::require_chat(options.protocol)?;
        let (old, token) = {
            let s = self.0.inner.lock();
            if self.view_revision(&s) != expected {
                return Err(conflict());
            }
            (s.store.dsh.clone(), s.store.local_token.clone())
        };
        if old
            .as_ref()
            .is_some_and(|s| s.active && s.options.protocol != options.protocol)
        {
            return Err(error("请先停用全部 DSH profile，再切换协议"));
        }
        let listener = self.0.registry.listener.prepare().await?;
        self.0.registry.update_ports();
        let mut input = Input::read(home, &options.profile)?;
        if preview.is_some_and(|v| v != input.revision()) {
            return Err(conflict());
        }
        let mut models = models::for_store(&self.0.inner.lock().store);
        if let Some(prices) = self.0.usage.lock().as_ref().and_then(|u| u.prices().ok()) {
            let (choices, _) = self.0.model_list.snapshot();
            for model in &mut models {
                let id = model["id"].as_str().unwrap_or_default();
                if let Some(meta) = prices.models_dev.metadata_from(id, choices.source(id)) {
                    for (key, value) in
                        [("contextWindow", meta.context), ("maxTokens", meta.output)]
                    {
                        if model.get(key).is_none() {
                            if let Some(value) = value {
                                model[key] = value.into();
                            }
                        }
                    }
                    if model.get("reasoningEfforts").is_none() {
                        if let Some(efforts) = meta.reasoning_efforts {
                            let efforts: BTreeMap<_, _> = efforts
                                .into_iter()
                                .filter_map(|(key, value)| {
                                    if key == "none" {
                                        Some(("off".to_owned(), value))
                                    } else if ["minimal", "low", "medium", "high", "xhigh", "max"]
                                        .contains(&key.as_str())
                                        && value.is_string()
                                    {
                                        Some((key, value))
                                    } else {
                                        None
                                    }
                                })
                                .collect();
                            if !efforts.is_empty() {
                                model["reasoningEfforts"] = serde_json::json!(efforts);
                            }
                        }
                    }
                }
            }
        }
        if options.model.is_none()
            && old
                .as_ref()
                .and_then(|s| s.for_profile(&options.profile))
                .is_none_or(|s| !s.active)
        {
            options.model = selection::effective(home, &options.profile)
                .ok()
                .and_then(|(input, _, _)| {
                    input
                        .configs
                        .get(DEFAULT)
                        .and_then(|c| string(c.get("model")))
                })
                .filter(|id| models.iter().any(|m| m["id"] == *id))
                .or_else(|| {
                    old.as_ref()
                        .and_then(|s| s.for_profile(&options.profile))
                        .and_then(|s| s.options.model)
                });
        }
        let token = self.0.registry.unique_local_token(self.0.client, &token);
        let previous = old.as_ref().and_then(|s| s.for_profile(&options.profile));
        // A provider imported now is among those that may take the web
        // tools, in the patch this attach writes.
        let mut imported = self.0.inner.lock().store.clone();
        let mut route_settings = imported.settings.clone();
        self.take_in(home, &options, &mut imported, listener.port, import)?;
        route_settings.port = listener.port;
        let snapshot = prepare_shared(
            &mut input,
            options.clone(),
            &token,
            &route_settings,
            &models,
            web::wanted(&imported),
            previous.as_ref(),
            old.as_ref(),
            keep_above,
        )?;
        let mut s = self.0.inner.lock();
        if self.view_revision_with_listener(&s, &listener.revision) != expected {
            return Err(conflict());
        }
        let mut next = imported;
        next.local_token = token;
        next.dsh = Some(snapshot);
        // Attaching a profile takes DSH over: a run for pi alone ends so.
        next.pi_only = false;
        if import != Import::Nothing && !next.initialized {
            next.mode = "auto".into();
        }
        next.initialized = true;
        next.resume = Some(super::model::Resume {
            home: home.to_owned(),
            desired: true,
            pair_hash: String::new(),
        });
        self.0.registry.listener.activate_with(
            self.0.client,
            listener.socket,
            self.0.registry.clone(),
            || {
                s.revision = commit(&self.0.data, home, &input, &next, &s.revision)?;
                self.replace_store(&mut s, next);
                if !s.running {
                    s.shutdown = Some(tokio::sync::watch::channel(false).0);
                }
                {
                    let editable = s.editable_mut();
                    editable.running = true;
                    editable.home = Some(home.to_owned());
                }
                s.error = None;
                self.0.admission.configure_store(&s.store, true);
                self.0.compaction.provider_names(&s.store.providers);
                self.wake_endpoint_prober();
                Ok(())
            },
        )?;
        drop(s);
        self.0.registry.changed();
        self.try_view()
    }
    /// Adds what an attach brings into `store`: with the first profile the
    /// providers DSH has, and where it was asked for DSH's own key of
    /// DeepSeek's as one that follows it, unless one is there that takes
    /// ordinary requests. Once a provider follows the key, a route DSH reaches
    /// DeepSeek by with it is one that follows it too, and no copy is made.
    fn take_in(
        &self,
        home: &Path,
        options: &Options,
        store: &mut super::model::Store,
        port: u16,
        import: Import,
    ) -> Result<()> {
        if import == Import::Nothing {
            return Ok(());
        }
        let asked = import == Import::FoundAndKey;
        let mut key = None;
        if asked || store.follows() {
            match self.0.accounts.api_key(home) {
                Ok(found) => key = Some(found.key),
                Err(message) if asked => return Err(error(message)),
                Err(_) => {}
            }
        }
        if asked {
            // Its requests go on to where the profile starts its sessions now
            // before they go to any other provider it has.
            let resolve = |name: &str| std::env::var(name).ok();
            let now = selection::read_current(home, &options.profile, store, &[port], &resolve);
            if now.is_ok_and(|now| now.current.state == super::current::Kind::Official) {
                add_followed(store)?;
            }
        }
        store.follow(key.as_deref());
        import_selection(home, options, store, port, key.as_deref())?;
        if asked {
            add_followed(store)?;
        }
        Ok(())
    }
    pub(super) async fn stop_dsh(&self, preserve: bool) -> Result<View> {
        let _listener = self.0.registry.lifecycle.lock().await;
        let _lifecycle = self.0.lifecycle.lock().await;
        {
            let mut s = self.0.inner.lock();
            self.hand_back_dsh(&mut s, (!preserve).then_some(false))?;
            if let Some(shutdown) = s.shutdown.take() {
                let _ = shutdown.send(true);
            }
            s.editable_mut().running = false;
            s.error = None;
            self.0.admission.configure_store(&s.store, false);
            self.wake_endpoint_prober();
        }
        self.0.registry.listener.deactivate(self.0.client).await?;
        self.0.clients.lock().clear();
        self.0.registry.changed();
        self.try_view()
    }
    /// Puts every attached profile back as it was, as stopping does. Unless
    /// `pi_only` is `None`, as Vela quits, the wish to come back attached is
    /// given up with that, keeping whether the gateway runs on for pi alone.
    /// The wish changes with the last profile put back: where one is refused,
    /// those left attached are still served, and come back with a restart.
    pub(super) fn hand_back_dsh(&self, s: &mut super::Inner, pi_only: Option<bool>) -> Result<()> {
        let preserve = pi_only.is_none();
        let wished = |next: &mut super::model::Store| {
            if let Some(resume) = next.resume.as_mut() {
                resume.desired = preserve && next.dsh.is_some();
            }
            if let Some(pi_only) = pi_only {
                next.pi_only = pi_only;
            }
        };
        let home = s
            .home
            .clone()
            .or_else(|| s.store.resume.as_ref().map(|r| r.home.clone()));
        let mut settled = false;
        if let Some(home) = &home {
            let mut next = s.store.clone();
            if let Some(revision) = settle_gone(&self.0.data, home, &mut next, &s.revision)? {
                s.revision = revision;
                self.replace_store(s, next.clone());
                settled = true;
            }
            // The loop below records the intent with the last profile it
            // restores; it may have none left to restore.
            settled |= settle_detached(home, &mut next)?;
            // A profile that left by the user's choice is given back without
            // its default, which is theirs.
            if settle_away(home, &mut next) || settled {
                s.revision = next.persist(&self.0.data.join("gateway.json"), &s.revision)?;
                self.replace_store(s, next);
            }
        }
        let snapshots = s
            .store
            .dsh
            .as_ref()
            .map(Snapshot::active_profiles)
            .unwrap_or_default();
        for (index, snapshot) in snapshots.iter().enumerate() {
            let home = home.as_deref().ok_or_else(|| error("DSH 恢复目录缺失"))?;
            let mut input = Input::read(home, &snapshot.options.profile)?;
            let model = selection::effective(home, &snapshot.options.profile)?
                .0
                .configs
                .get(DEFAULT)
                .and_then(|c| string(c.get("model")));
            restore(snapshot, &mut input)?;
            let last = index + 1 == snapshots.len();
            if !last {
                input.environment.after = input.environment.before.clone().unwrap_or_default();
                input.credentials.after = input.credentials.before.clone().unwrap_or_default();
                for change in [&mut input.home_patch, &mut input.settings]
                    .into_iter()
                    .flatten()
                {
                    change.after = change.before.clone().unwrap_or_default();
                }
            }
            let mut next = s.store.clone();
            if let Some(dsh) = next.dsh.as_mut() {
                dsh.profiles = dsh.entries();
                if let Some(profile) = dsh.profiles.get_mut(&snapshot.options.profile) {
                    profile.active = false;
                    profile.options.model = model;
                    profile.web = Default::default();
                }
                if dsh.options.profile == snapshot.options.profile {
                    dsh.web = Default::default();
                }
                dsh.active = dsh.profiles.values().any(|p| p.active);
            }
            if last {
                wished(&mut next);
            }
            s.revision = commit(&self.0.data, home, &input, &next, &s.revision)?;
            self.replace_store(s, next);
        }
        // With no profile attached, the wish is kept on its own.
        if snapshots.is_empty()
            && (settled || pi_only.is_some_and(|pi_only| pi_only != s.store.pi_only))
        {
            let mut next = s.store.clone();
            wished(&mut next);
            s.revision = next.persist(&self.0.data.join("gateway.json"), &s.revision)?;
            self.replace_store(s, next);
        }
        Ok(())
    }
    /// DSH's directory and the attached profiles, while the gateway runs as
    /// DSH's own.
    fn attached_dsh(&self) -> Option<(PathBuf, Vec<String>)> {
        let s = self.0.inner.lock();
        if self.0.client != ClientId::Dsh || !s.taken_over() {
            return None;
        }
        let names: Vec<_> = s
            .store
            .dsh
            .as_ref()?
            .entries()
            .into_values()
            .filter(|p| p.active)
            .map(|p| p.options.profile)
            .collect();
        let home = s.home.clone().filter(|_| !names.is_empty())?;
        Some((home, names))
    }
    /// Follows, while the gateway runs, the default the user chooses in DSH
    /// itself: a profile whose sessions now start elsewhere takes its web
    /// tools back from the gateway, and one whose sessions start with the
    /// route again sends them there again, with no restart and nothing saved
    /// here. Nothing else of a profile is written: not its route, nor the
    /// default of any layer. Called round after round; the profiles are read
    /// only when one of the files that name a default has changed since the
    /// round before looked.
    pub fn follow_dsh(&self, watch: &mut Watch) {
        let stamps = |(home, names): (PathBuf, Vec<String>)| {
            let profiles = names.iter().map(|name| home.join("profiles").join(name));
            let seen: Vec<_> = profiles
                .map(|dir| dir.join(PATCH))
                .chain([home.join(PATCH), home.join("settings.yaml")])
                .map(|path| crate::auth_cache::user_path_state(&path))
                .collect();
            (home, seen)
        };
        let Some((home, seen)) = self.attached_dsh().map(stamps) else {
            watch.0 = None;
            return;
        };
        if watch.0.as_ref() == Some(&seen) {
            return;
        }
        // Whatever starts, stops or attaches meanwhile reads the profiles
        // itself, and is not waited for: the round after it looks again.
        let (Ok(_listener), Ok(_lifecycle)) = (
            self.0.registry.lifecycle.try_lock(),
            self.0.lifecycle.try_lock(),
        ) else {
            return;
        };
        let settled = self.settle_dsh_defaults(&home);
        // Where each profile's sessions start is on DSH's page, which is
        // told again whatever was settled: a default picked a second time
        // while away settles nothing and still names another provider.
        self.changed();
        // What was seen before anything was done is what has been followed,
        // whether or not all of it could be written. A file changed while this
        // round was at work, by DSH or by the round itself, is read again by
        // the next, which finds nothing left to write of this one's; and what
        // could not be written is tried again once a file changes.
        watch.0 = Some(seen);
        if let Err(error) = settled {
            if let Some(record) =
                crate::events::Record::configuration_failure(ClientId::Dsh, &error, false)
            {
                if let Some(events) = self.0.diagnostics.lock().as_ref() {
                    events.emit(record);
                }
            }
        }
    }
    /// With both lifecycle locks held.
    fn settle_dsh_defaults(&self, home: &Path) -> Result<()> {
        let mut s = self.0.inner.lock();
        if !s.taken_over() || s.home.as_deref() != Some(home) {
            return Ok(());
        }
        let mut next = s.store.clone();
        let moved = settle_away(home, &mut next);
        // Nothing but the tools' settings is written from here, whatever has
        // become of a profile's route and of the defaults around it by hand.
        let (sent, refused) = settle_tools(home, &mut next);
        if moved || sent {
            // Kept whatever became of the profiles that were refused.
            s.revision = next.persist(&self.0.data.join("gateway.json"), &s.revision)?;
            self.replace_store(&mut s, next);
            drop(s);
            self.0.registry.changed();
        }
        refused
    }
}
/// What an attach takes into the gateway beside the profile.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Import {
    Nothing,
    /// The providers DSH's profiles have.
    Found,
    /// Those, and DSH's own key of DeepSeek's.
    FoundAndKey,
}
/// What the poll last saw of the files that say where the sessions of the
/// attached profiles start.
#[derive(Default)]
pub struct Watch(Option<Vec<Option<crate::auth_cache::PathState>>>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredProvider {
    pub profile: String,
    pub name: String,
    pub models: Vec<String>,
    pub error: Option<String>,
}
fn discover(
    home: &Path,
    preferred: &str,
    store: &super::model::Store,
    port: u16,
) -> Result<Vec<(DiscoveredProvider, Option<selection::Selection>)>> {
    let mut profiles = selection::profiles(home)?;
    profiles.sort_by_key(|p| (p != "desktop", p != preferred, p.clone()));
    let mut found = Vec::new();
    // What cannot be read keeps nothing else out.
    let refused = |profile: &str, name: &str, error: AppError| {
        let view = DiscoveredProvider {
            profile: profile.to_owned(),
            name: name.to_owned(),
            models: vec![],
            error: Some(error.message),
        };
        (view, None)
    };
    for profile in profiles {
        let input = match selection::effective(home, &profile) {
            Ok((input, ..)) => input,
            Err(error) => {
                found.push(refused(&profile, &profile, error));
                continue;
            }
        };
        let Some(routes) = input
            .configs
            .get(PI)
            .and_then(|c| c.get_mapping("providers"))
        else {
            continue;
        };
        for id in routes
            .keys()
            .filter_map(|k| k.as_scalar().map(|v| v.as_string()))
        {
            if id == ROUTE {
                continue;
            }
            let selection = selection::read_provider(
                home,
                &profile,
                store,
                &[port],
                &|name| std::env::var(name).ok(),
                Some(&id),
            );
            let mut selection = match selection {
                Ok(selection) => selection,
                Err(error) => {
                    found.push(refused(&profile, &id, error));
                    continue;
                }
            };
            if id == selection::BUILT_IN {
                // DSH knows how and where its own route to DeepSeek is
                // reached: the route need not say.
                let route = routes.get_mapping(&id);
                let said = |key: &str| route.as_ref().is_some_and(|r| r.contains_key(key));
                if !said("api") {
                    selection.current.protocol = Some(Protocol::ChatCompletions);
                }
                if !said("baseURL") {
                    selection.pair.base_url = Some(super::account::DEEPSEEK_BASE.into());
                }
            }
            let issue = if selection.current.protocol != Some(Protocol::ChatCompletions) {
                Some("请将供应商协议改为 Chat Completions".into())
            } else if selection.pair.token.is_none() || selection.pair.base_url.is_none() {
                Some("未读取到 API 地址或凭据".into())
            } else {
                None
            };
            let view = DiscoveredProvider {
                profile: profile.clone(),
                name: selection.current.provider_name.clone().unwrap_or(id),
                models: selection.models.clone(),
                error: issue,
            };
            found.push((view, Some(selection)));
        }
    }
    Ok(found)
}
/// Adds DSH's own key of DeepSeek's as a provider that follows it and takes
/// ordinary requests, unless `store` has one.
fn add_followed(store: &mut super::model::Store) -> Result<()> {
    use super::deepseek::{addition, Key, NAME};
    let copy = addition(store, ClientId::Dsh, &Key::Dsh, NAME, true)?;
    let copies = copy.into_iter().collect();
    store.edit(super::model::Edit::ImportCopies { copies }, false)
}
/// Adds the providers DSH's profiles have to `store`; one that reaches
/// DeepSeek with `followed` is made to follow that key.
fn import_selection(
    home: &Path,
    options: &Options,
    store: &mut super::model::Store,
    port: u16,
    followed: Option<&str>,
) -> Result<()> {
    models::require_chat(options.protocol)?;
    let mut discovered_models: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (view, selection) in discover(home, &options.profile, store, port)? {
        if view.error.is_some() {
            continue;
        }
        let Some(selection) = selection else { continue };
        if matches!(selection.current.state, super::current::Kind::Gateway) {
            continue;
        }
        let (Some(base), Some(token)) = (selection.pair.base_url, selection.pair.token) else {
            continue;
        };
        let base = super::model::base_url(&base, port)?
            .as_str()
            .trim_end_matches('/')
            .to_owned();
        // One kept to what it takes over answers nothing else: the provider
        // DSH has is not among Vela's by it.
        let existing = store
            .providers
            .iter()
            .find(|p| p.base_url == base && p.token == token && !p.special_only)
            .map(|p| p.id.clone());
        let id = if let Some(id) = existing {
            if store
                .grok_connections
                .get(&id)
                .is_some_and(|c| c.protocol != Protocol::ChatCompletions)
            {
                return Err(error("已有 DSH 供应商协议不同，请编辑为 Chat Completions"));
            }
            id
        } else if followed == Some(&*token) && super::deepseek::own_origin(&base) {
            add_followed(store)?;
            store.follow(followed);
            let added = store.providers.last();
            added.ok_or_else(|| error("未生成供应商"))?.id.clone()
        } else {
            store.settings.port = port;
            // No form says what a provider found in a profile takes over.
            let taken = super::model::DelegateEdit::default()
                .or_everything(ClientId::Dsh, super::deepseek::official(&base));
            store.edit(
                super::model::Edit::SaveDshProvider {
                    buffer_complete_response: None,
                    take_web_search: taken.take_web_search,
                    take_web_fetch: taken.take_web_fetch,
                    endless_mode: None,
                    upstream_retry_seconds: None,
                    normal_retry_seconds: None,
                    risk_codes: None,
                    retry_intensity: None,
                    limit_retry_seconds: None,
                    limit_rest_seconds: None,
                    quota_access_token: None,
                    id: None,
                    base_url: base,
                    token,
                    name: Some(view.name),
                    protocol: Protocol::ChatCompletions,
                    abilities: None,
                    kind: None,
                    quota_off: None,
                    special_only: None,
                },
                false,
            )?;
            store
                .providers
                .last()
                .ok_or_else(|| error("未生成供应商"))?
                .id
                .clone()
        };
        discovered_models
            .entry(id)
            .or_default()
            .extend(selection.models);
    }
    let official_ids: Vec<_> = models::for_store(store)
        .iter()
        .filter_map(|m| m["id"].as_str().map(str::to_owned))
        .collect();
    for (id, models) in discovered_models {
        let mapping = store
            .dsh_models
            .entry(id.clone())
            .or_insert_with(|| {
                let inferred = ModelMapping::infer(&models);
                ModelMapping(
                    official_ids
                        .iter()
                        .map(|id| {
                            let target = inferred
                                .resolve(id)
                                .map(str::to_owned)
                                .or_else(|| models.contains(id).then(|| id.clone()));
                            (id.clone(), target)
                        })
                        .collect(),
                )
            })
            .clone();
        if let Some(p) = store.providers.iter_mut().find(|p| p.id == id) {
            if p.allowed_models.as_ref() != Some(&mapping.allowed()) {
                p.version = uuid::Uuid::new_v4().to_string();
            }
            p.allowed_models = Some(mapping.allowed());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    pub(super) fn prepare(
        input: &mut Input,
        options: Options,
        token: &str,
        port: u16,
        models: &[serde_json::Value],
        previous: Option<&Snapshot>,
    ) -> Result<Snapshot> {
        prepare_shared(
            input,
            options,
            token,
            &super::super::model::Settings {
                port,
                ..Default::default()
            },
            models,
            web::Wanted::default(),
            previous,
            previous,
            false,
        )
    }
    pub(super) fn current(
        home: &Path,
        store: &crate::gateway::model::Store,
        ports: &[u16],
        resolve: &impl Fn(&str) -> Option<String>,
    ) -> crate::gateway::current::Current {
        status(home, store, ports, resolve).0
    }
    impl Gateway {
        pub async fn attach_dsh(
            &self,
            home: &Path,
            options: Options,
            expected: &str,
            preview: Option<&str>,
        ) -> Result<View> {
            if self.0.client != ClientId::Dsh {
                return Err(error("此操作仅适用于 DSH"));
            }
            let _listener = self.0.registry.lifecycle.lock().await;
            let _lifecycle = self.0.lifecycle.lock().await;
            self.attach_dsh_locked(home, options, expected, preview, Import::Found, false)
                .await
        }
    }
    const PATCH_TEXT: &str = "# profile comment\n- id: unrelated\n  config:\n    callback: !!js process.cwd() # keep tag\n- id: llm-pi-ai\n  config:\n    extra: keep\n    providers:\n      existing:\n        api: openai-completions\n        baseURL: https://example.invalid/v1 # keep endpoint\n        models: [{id: existing-model}]\n";
    pub(super) fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("profiles/default");
        fs::create_dir_all(&profile).unwrap();
        fs::write(
            profile.join("package.json"),
            r#"{"dsh":{"profile":{"bundles":["fixture-bundle"]}}}"#,
        )
        .unwrap();
        let bundle = profile.join("node_modules/fixture-bundle");
        fs::create_dir_all(&bundle).unwrap();
        fs::write(
            bundle.join("package.json"),
            r#"{"dsh":{"bundle":{"patch":"./cordis.patch.yml"}}}"#,
        )
        .unwrap();
        fs::write(bundle.join(PATCH),"- insert:\n    - id: llm-pi-ai\n      name: '@deepseek-ai/dsh-llm-pi-ai'\n      config:\n        providers:\n          inherited: {api: openai-completions, baseURL: 'https://example.invalid/v1'}\n    - id: agent-default-model\n      name: '@deepseek-ai/dsh-agent-default-model'\n      config: {provider: deepseek-official, model: native}\n").unwrap();
        fs::write(profile.join(PATCH), PATCH_TEXT).unwrap();
        fs::write(dir.path().join(".env"), "# keep env\nOTHER=fixture\n").unwrap();
        fs::write(
            dir.path().join(".credentials.yaml"),
            "version: 1\nrefs:\n  OTHER: fixture\nrecords: {} # keep OAuth records\n",
        )
        .unwrap();
        dir
    }
    fn options(protocol: Protocol) -> Options {
        Options {
            profile: "default".into(),
            protocol,
            model: Some("fixture-model".into()),
            make_default: true,
        }
    }
    #[test]
    fn three_protocols_preserve_yaml_and_restore_owned_fields() {
        for protocol in [
            Protocol::ChatCompletions,
            Protocol::Responses,
            Protocol::Messages,
        ] {
            let dir = fixture();
            let mut input = Input::read(dir.path(), "default").unwrap();
            let snap = prepare(
                &mut input,
                options(protocol),
                "fixture-local",
                43721,
                &[],
                None,
            )
            .unwrap();
            assert!(input.patch.after.contains("# profile comment"));
            for keep in [
                "!!js process.cwd()",
                "# keep endpoint",
                "extra: keep",
                "existing:",
            ] {
                assert!(
                    input.patch.after.contains(keep),
                    "lost {keep}: {}",
                    input.patch.after
                );
            }
            let route = owned_route(&sequence(&input.patch.after).unwrap())
                .unwrap()
                .unwrap();
            assert_eq!(string(route.get("api")).as_deref(), Some(api(protocol)));
            assert_eq!(
                string(route.get("baseURL")).unwrap().ends_with("/v1"),
                protocol != Protocol::Messages
            );
            assert!(input.credentials.after.contains("version: 1"));
            assert!(input.credentials.after.contains("# keep OAuth records"));
            for (p, c) in [
                (input.dir.join(PATCH), &input.patch),
                (dir.path().join(".env"), &input.environment),
                (dir.path().join(".credentials.yaml"), &input.credentials),
            ] {
                storage::atomic_write(&p, c.after.as_bytes(), None).unwrap();
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                for p in [".env", ".credentials.yaml"] {
                    assert_eq!(
                        fs::metadata(dir.path().join(p))
                            .unwrap()
                            .permissions()
                            .mode()
                            & 0o777,
                        0o600
                    );
                }
            }
            let current = fs::read_to_string(input.dir.join(PATCH))
                .unwrap()
                .replace("extra: keep", "extra: edited");
            fs::write(input.dir.join(PATCH), current).unwrap();
            let mut current = Input::read(dir.path(), "default").unwrap();
            restore(&snap, &mut current).unwrap();
            assert!(current.patch.after.contains("extra: edited"));
            assert!(!current.patch.after.contains("vela"));
            assert_eq!(current.environment.after, "# keep env\nOTHER=fixture\n");
            assert!(!current.credentials.after.contains(KEY));
            assert!(current.credentials.after.contains("OTHER: fixture"));
            let rows = sequence(&current.patch.after).unwrap();
            assert!(find_row(&rows, DEFAULT).unwrap().is_none());
        }
    }
    #[test]
    fn the_key_s_line_comes_and_goes_and_leaves_the_environment_as_it_was() {
        let set = |token: &str| format!("{KEY}={token}");
        // Added and taken out again and again: the same bytes each time.
        for original in [
            "",
            "OTHER=fixture\n",
            "OTHER=fixture",
            "# keep env\r\nOTHER=fixture\r\n",
            "# keep env\r\nOTHER=fixture",
        ] {
            let mut raw = original.to_owned();
            for token in ["fixture-a", "fixture-b", "fixture-a"] {
                raw = env_set(&raw, Some(&set(token))).unwrap();
                assert_eq!(env_value(&raw).unwrap(), Some(set(token)), "{original:?}");
                raw = env_set(&raw, None).unwrap();
                assert_eq!(raw, original);
            }
        }
        // One that was there before, first or last, comes back as it was.
        for original in [
            format!("{KEY}=fixture-old\nOTHER=fixture\n"),
            format!("OTHER=fixture\n{KEY}=fixture-old"),
            format!("{KEY}=fixture-old\r\nOTHER=fixture\r\n"),
            format!("OTHER=fixture\r\nexport {KEY}=fixture-old\r\n"),
        ] {
            let old = env_value(&original).unwrap();
            let raw = env_set(&original, Some(&set("fixture-new"))).unwrap();
            assert_eq!(env_value(&raw).unwrap(), Some(set("fixture-new")));
            assert_eq!(env_set(&raw, old.as_deref()).unwrap(), original);
        }
        // Taken out first or in the middle, with its end and only its line.
        assert_eq!(
            env_set(&format!("{KEY}=fixture\r\nOTHER=fixture\r\n"), None).unwrap(),
            "OTHER=fixture\r\n"
        );
        assert_eq!(
            env_set(&format!("A=1\n{KEY}=fixture\nB=2"), None).unwrap(),
            "A=1\nB=2"
        );
        // A comment that reads like the line is not the line.
        assert_eq!(
            env_set(
                &format!("# {KEY}=fixture-old\n{KEY}=fixture-old\n"),
                Some(&set("fixture-new"))
            )
            .unwrap(),
            format!("# {KEY}=fixture-old\n{KEY}=fixture-new\n")
        );
    }
    #[test]
    fn collision_external_edit_dynamic_config_and_old_credentials_are_preserved() {
        let dir = fixture();
        let mut input = Input::read(dir.path(), "default").unwrap();
        let snapshot = prepare(
            &mut input,
            options(Protocol::ChatCompletions),
            "fixture-local",
            43721,
            &[],
            None,
        )
        .unwrap();
        input.patch.before = Some(input.patch.after.replace("fixture-model", "external-model"));
        input.environment.before = Some(input.environment.after.clone());
        input.credentials.before = Some(input.credentials.after.clone());
        assert!(restore(&snapshot, &mut input).is_err());
        assert!(prepare(
            &mut input,
            options(Protocol::ChatCompletions),
            "fixture-local",
            43721,
            &[],
            None
        )
        .is_err());
        let mut input = Input::read(dir.path(), "default").unwrap();
        input.patch.before = Some("- id: llm-pi-ai\n  config: !!js process.env.CONFIG\n".into());
        assert!(prepare(
            &mut input,
            options(Protocol::Messages),
            "fixture-local",
            43721,
            &[],
            None
        )
        .is_err());
        assert!(credentials(Some("refs: {}\n")).is_err());
    }
    #[tokio::test]
    async fn profile_attach_sync_stop_and_recovery_use_shared_listener() {
        let dir = fixture();
        let primary = Gateway::new(dir.path().join("data")).unwrap();
        let gateway = primary.dsh_companion(dir.path().join("data/dsh")).unwrap();
        let listener = gateway.listener_view();
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        drop(socket);
        gateway.set_listener_port(port, &listener.revision).unwrap();
        {
            let mut state = gateway.0.inner.lock();
            let mut store = state.store.clone();
            {
                let protocol = Protocol::ChatCompletions;
                store
                    .edit(
                        super::super::Edit::SaveDshProvider {
                            buffer_complete_response: None,
                            take_web_search: None,
                            take_web_fetch: None,
                            endless_mode: None,
                            upstream_retry_seconds: None,
                            normal_retry_seconds: None,
                            risk_codes: None,
                            retry_intensity: None,
                            limit_retry_seconds: None,
                            limit_rest_seconds: None,
                            quota_access_token: None,
                            id: None,
                            base_url: "https://example.invalid/v1".into(),
                            token: format!("fixture-{}", api(protocol)),
                            name: None,
                            protocol,
                            abilities: None,
                            kind: None,
                            quota_off: None,
                            special_only: None,
                        },
                        false,
                    )
                    .unwrap();
                let p = store.providers.last_mut().unwrap();
                p.queued = true;
                p.allowed_models = Some(vec![api(protocol).into()]);
            }
            state.revision = store
                .persist(&gateway.0.data.join("gateway.json"), &state.revision)
                .unwrap();
            state.editable_mut().store = store;
        }
        let preview = gateway.preview_dsh(dir.path(), Some("default")).unwrap();
        assert_eq!(preview.models, vec![models::FLASH, models::PRO]);
        let view = gateway
            .attach_dsh(
                dir.path(),
                options(Protocol::ChatCompletions),
                &gateway.try_view().unwrap().revision,
                Some(&preview.revision),
            )
            .await
            .unwrap();
        assert!(view.running);
        assert_eq!(view.listener.running_clients, vec![ClientId::Dsh]);
        let preview = gateway.preview_dsh(dir.path(), Some("default")).unwrap();
        let view = gateway
            .attach_dsh(
                dir.path(),
                options(Protocol::ChatCompletions),
                &view.revision,
                Some(&preview.revision),
            )
            .await
            .unwrap();
        assert!(view.running);
        assert!(!gateway.stop().await.unwrap().running);
        assert!(
            !fs::read_to_string(dir.path().join("profiles/default/cordis.patch.yml"))
                .unwrap()
                .contains("vela")
        );
    }
    #[test]
    fn failed_multi_file_write_restores_written_files_and_keeps_external_changes() {
        let dir = fixture();
        let data = dir.path().join("data");
        storage::private_dir(&data).unwrap();
        let mut input = Input::read(dir.path(), "default").unwrap();
        let snapshot = prepare(
            &mut input,
            options(Protocol::ChatCompletions),
            "fixture-local",
            43721,
            &[],
            None,
        )
        .unwrap();
        let store = super::super::model::Store {
            dsh: Some(snapshot),
            ..Default::default()
        };
        let patch_before = text(&input.dir.join(PATCH)).unwrap();
        // The environment file changes after the snapshot was read.
        fs::write(dir.path().join(".env"), "EXTERNAL=fixture\n").unwrap();
        let failure =
            commit(&data, dir.path(), &input, &store, &storage::revision(None)).unwrap_err();
        assert_eq!(failure.code, code::CONFLICT);
        assert_eq!(
            text(&dir.path().join(".env")).unwrap().as_deref(),
            Some("EXTERNAL=fixture\n")
        );
        assert_eq!(text(&input.dir.join(PATCH)).unwrap(), patch_before);
        assert!(!data.join("gateway.json").exists());

        fs::write(dir.path().join(".env"), input.environment.before.unwrap()).unwrap();
        let input = Input::read(dir.path(), "default").unwrap();
        let mut input = input;
        prepare(
            &mut input,
            options(Protocol::ChatCompletions),
            "fixture-local",
            43721,
            &[],
            None,
        )
        .unwrap();
        commit(&data, dir.path(), &input, &store, &storage::revision(None)).unwrap();
        assert!(text(&data.join("gateway.json"))
            .unwrap()
            .unwrap()
            .contains("fixture-local"));
    }
    #[test]
    fn multiline_flow_mapping_trailing_integer_matches_single_line_route_snapshot() {
        let dir = fixture();
        let mut input = Input::read(dir.path(), "default").unwrap();
        let snapshot = prepare(
            &mut input,
            options(Protocol::ChatCompletions),
            "fixture-local",
            43721,
            &[],
            None,
        )
        .unwrap();
        let pretty_patch = input.patch.after.replace(
            "\"streamIdleTimeoutMs\":300000,\"websocketConnectTimeoutMs\":300000}",
            "\"streamIdleTimeoutMs\": 300000,\n              \"websocketConnectTimeoutMs\": 300000\n            }",
        );
        assert_ne!(pretty_patch, input.patch.after);
        input.patch.before = Some(pretty_patch);
        input.environment.before = Some(input.environment.after.clone());
        input.credentials.before = Some(input.credentials.after.clone());
        restore(&snapshot, &mut input).unwrap();
    }
}

#[cfg(test)]
mod profile_editor_tests;

#[cfg(test)]
mod routing_tests;

#[cfg(test)]
mod yaml_tests;
