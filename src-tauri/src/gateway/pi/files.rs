//! pi's takeover: the node in `models.json` and the default model in
//! `settings.json`, and what the store keeps of both.
//!
//! A change of pi's files first records in the store what each file held
//! and is to hold, then writes them one by one, then keeps what it wrote. A
//! change cut off in between is finished at the next start, stop or sync,
//! or when Vela opens again: a file that holds what it is to hold is done,
//! one that still holds what it held is written, and one that holds neither
//! was changed outside and is left as it is.
use super::document::{self, Models, Settings, MODEL, PROVIDER, SCOPE};
use super::models::{self as nodes, Node};
use super::*;
use crate::locks::{DirLock, Terms};
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;

pub(crate) const MODELS_FILE: &str = "models.json";
pub(crate) const SETTINGS_FILE: &str = "settings.json";
const AUTH_FILE: &str = "auth.json";
/// pi's own terms for the lock on `settings.json`: a holder unseen for ten
/// seconds is gone. pi waits for it a fifth of a second; Vela a little longer.
const SETTINGS_LOCK: Terms = Terms {
    stale: Duration::from_secs(10),
    wait: Duration::from_secs(3),
};

/// What the gateway wrote into pi's files, kept in the store.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Snapshot {
    /// pi's directory the files are in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::gateway) home: Option<PathBuf>,
    /// The node as last written; none while there is none of the gateway's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::gateway) node: Option<Node>,
    /// `models.json` was made by the gateway, and goes once it holds nothing.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(in crate::gateway) created: bool,
    /// The model the user wants as pi's default, written whenever the
    /// gateway runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::gateway) default_model: Option<String>,
    /// What was written into `settings.json` for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::gateway) default: Option<Applied>,
    /// A change whose files are being written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::gateway) pending: Option<Box<Pending>>,
}
impl Snapshot {
    pub(in crate::gateway) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
    /// What it holds of `home`; nothing of another directory.
    fn of(&self, home: &Path) -> Self {
        if self.home.as_deref() == Some(home) {
            Self {
                pending: None,
                ..self.clone()
            }
        } else {
            Self {
                home: Some(home.to_owned()),
                default_model: self.default_model.clone(),
                ..Self::default()
            }
        }
    }
}

/// The default model as written into `settings.json`, and what the keys
/// held before, as the file spelled it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Applied {
    pub(in crate::gateway) model: String,
    pub(in crate::gateway) provider_before: Option<String>,
    pub(in crate::gateway) model_before: Option<String>,
    /// `vela/*` was added to the user's `enabledModels`.
    pub(in crate::gateway) scoped: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    /// What the store keeps once the files are written.
    pub(in crate::gateway) next: Snapshot,
    /// By file name.
    pub(in crate::gateway) files: BTreeMap<String, Step>,
}

/// One file of a change: its revisions before and after, and the edit that
/// takes it from one to the other.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub(in crate::gateway) before: String,
    pub(in crate::gateway) after: String,
    pub(in crate::gateway) edit: FileEdit,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FileEdit {
    /// The node put in, or taken out; a file the gateway `made` goes once
    /// no more than an empty `providers` is left of it.
    Node { node: Option<Node>, made: bool },
    /// Keys set to the JSON given, or taken out, then `vela/*` added to or
    /// taken out of `enabledModels`.
    Settings {
        keys: Vec<(String, Option<String>)>,
        scope: Option<bool>,
    },
}

fn read(path: &Path) -> Result<Option<String>> {
    storage::read_user_optional(path)?
        .map(String::from_utf8)
        .transpose()
        .map_err(|_| AppError::new(code::CONFIG, "pi 的配置文件不是 UTF-8 文本，请修正后重试"))
}
fn revision(text: Option<&str>) -> String {
    storage::revision(text.map(str::as_bytes))
}
fn changed() -> AppError {
    AppError::new(code::CONFLICT, "pi 的配置文件已被外部修改，请重试")
}
/// `edit` done on `current`; none where the file is to go.
fn apply(edit: &FileEdit, current: Option<&str>) -> Result<Option<String>> {
    match edit {
        FileEdit::Node {
            node: Some(node), ..
        } => Ok(Some(match current {
            Some(text) => Models::parse(text)?.with_node(node)?,
            None => document::fresh(node),
        })),
        FileEdit::Node { node: None, made } => {
            let Some(text) = current else {
                return Ok(None);
            };
            let out = Models::parse(text)?
                .without()?
                .unwrap_or_else(|| text.to_owned());
            Ok((!(*made && document::is_shell(&out))).then_some(out))
        }
        FileEdit::Settings { keys, scope } => {
            if current.is_none() && keys.iter().all(|(_, v)| v.is_none()) && *scope != Some(true) {
                return Ok(None);
            }
            let mut settings = Settings::parse(current)?;
            for (key, value) in keys {
                settings = settings.with(key, value.as_deref())?;
            }
            settings = match scope {
                Some(true) => settings.with_pattern(SCOPE)?,
                Some(false) => settings.without_pattern(SCOPE)?,
                None => settings,
            };
            Ok(Some(settings.raw().to_owned()))
        }
    }
}
/// Writes `text`, or removes the file with none, where it still holds `expected`.
fn put(path: &Path, expected: Option<&str>, text: Option<&str>) -> Result<()> {
    let expected = revision(expected);
    match text {
        Some(text) => storage::atomic_write_user(path, text.as_bytes(), Some(&expected)),
        None => {
            if revision(read(path)?.as_deref()) != expected {
                return Err(changed());
            }
            storage::remove_user_file(path)
        }
    }
}
/// Takes pi's lock on `settings.json`, where pi's directory is there.
fn lock_settings(home: &Path) -> Result<Option<DirLock>> {
    if !home.is_dir() {
        return Ok(None);
    }
    DirLock::acquire(&home.join(format!("{SETTINGS_FILE}.lock")), SETTINGS_LOCK)?
        .map(Some)
        .ok_or_else(|| AppError::new(code::BUSY, "pi 正在改写 settings.json，请稍后重试"))
}

/// What stands of the node: `found` in the file against what was `written`.
/// A node gone while the gateway runs was changed outside.
fn node_state(found: Option<&Value>, written: Option<&Node>, running: bool) -> PiNodeState {
    match (found, written) {
        (None, None) => PiNodeState::Absent,
        (Some(_), None) => PiNodeState::Foreign,
        (Some(found), Some(written)) if *found == written.value() => PiNodeState::Managed,
        (None, Some(_)) if !running => PiNodeState::Absent,
        _ => PiNodeState::Modified,
    }
}
/// `auth.json` holds a login named `vela`, which pi takes over the node's key.
fn auth_conflict(raw: Option<&[u8]>) -> bool {
    raw.and_then(|raw| serde_json::from_slice::<Value>(raw).ok())
        .is_some_and(|auth| auth.get(document::NODE).is_some())
}
fn default_changed(settings: &Settings, applied: &Applied) -> bool {
    settings.get(PROVIDER) != Some(&Value::from(document::NODE))
        || settings.get(MODEL) != Some(&Value::from(applied.model.as_str()))
}
/// Whether `pattern` takes in `name` as pi's `enabledModels` matches one:
/// `*` within a part of the path, `?` one character, case aside.
fn glob(pattern: &[u8], name: &[u8]) -> bool {
    match (pattern.first(), name.first()) {
        (None, _) => name.is_empty(),
        (Some(b'*'), _) => {
            glob(&pattern[1..], name)
                || (name.first().is_some_and(|c| *c != b'/') && glob(pattern, &name[1..]))
        }
        (Some(b'?'), Some(c)) if *c != b'/' => glob(&pattern[1..], &name[1..]),
        (Some(p), Some(c)) if p.eq_ignore_ascii_case(c) => glob(&pattern[1..], &name[1..]),
        _ => false,
    }
}
fn covers(scope: &[&str], model: &str) -> bool {
    let full = format!("{}/{model}", document::NODE);
    scope
        .iter()
        .any(|p| glob(p.as_bytes(), full.as_bytes()) || glob(p.as_bytes(), model.as_bytes()))
}
/// The edit that makes `model` pi's default. Values written before by the
/// gateway and still standing keep what the keys held before them.
fn default_edit(
    settings: &Settings,
    applied: Option<&Applied>,
    model: &str,
) -> (FileEdit, Applied) {
    let kept = applied.filter(|applied| !default_changed(settings, applied));
    let (provider_before, model_before, scoped) = match kept {
        Some(applied) => (
            applied.provider_before.clone(),
            applied.model_before.clone(),
            applied.scoped,
        ),
        None => (settings.spelled(PROVIDER), settings.spelled(MODEL), false),
    };
    let add = !scoped
        && settings
            .scope()
            .is_some_and(|scope| !scope.is_empty() && !covers(&scope, model));
    let quoted = |text: &str| serde_json::to_string(text).expect("a string serializes");
    (
        FileEdit::Settings {
            keys: vec![
                (PROVIDER.into(), Some(quoted(document::NODE))),
                (MODEL.into(), Some(quoted(model))),
            ],
            scope: add.then_some(true),
        },
        Applied {
            model: model.into(),
            provider_before,
            model_before,
            scoped: scoped || add,
        },
    )
}
/// The edit that puts back what the default replaced; none where it was
/// changed outside since.
fn restore_edit(settings: &Settings, applied: &Applied) -> Option<FileEdit> {
    (!default_changed(settings, applied)).then(|| FileEdit::Settings {
        keys: vec![
            (PROVIDER.into(), applied.provider_before.clone()),
            (MODEL.into(), applied.model_before.clone()),
        ],
        scope: applied.scoped.then_some(false),
    })
}
fn foreign() -> AppError {
    AppError::new(
        code::CONFLICT,
        "pi 的 models.json 已有不是 Vela 写入的 vela 节点，请改名或删除后再启用",
    )
}
fn logged_in() -> AppError {
    AppError::new(
        code::CONFLICT,
        "pi 的 auth.json 已有名为 vela 的登录，pi 会用它代替网关的 Key；请先在 pi 中退出该登录",
    )
}

impl Gateway {
    /// Keeps `pi` in the store, and on disk.
    fn save_pi(&self, s: &mut Inner, pi: Snapshot) -> Result<()> {
        let mut next = s.store.clone();
        next.pi = pi;
        s.revision = next.persist(&self.0.data.join("gateway.json"), &s.revision)?;
        s.editable_mut().store.pi = next.pi;
        Ok(())
    }
    /// Writes `edits` into pi's files in `home` and keeps `next`. Each edit
    /// comes with its file as read when the gateway's part of it was found
    /// there: one changed since is not written, and the change fails. A file
    /// the edit leaves as it is is not written.
    fn commit_pi(
        &self,
        s: &mut Inner,
        home: &Path,
        edits: Vec<(&str, Option<String>, FileEdit)>,
        mut next: Snapshot,
    ) -> Result<()> {
        #[cfg(test)]
        if let Some(change) = MEANWHILE.take() {
            change();
        }
        next.home = Some(home.to_owned());
        next.pending = None;
        let mut files = BTreeMap::new();
        let mut writes = Vec::new();
        for (name, before, edit) in edits {
            let path = home.join(name);
            let after = apply(&edit, before.as_deref())?;
            if after == before {
                continue;
            }
            files.insert(
                name.to_owned(),
                Step {
                    before: revision(before.as_deref()),
                    after: revision(after.as_deref()),
                    edit,
                },
            );
            writes.push((path, before, after));
        }
        if !writes.is_empty() {
            let mut pending = s.store.pi.clone();
            pending.pending = Some(Box::new(Pending {
                next: next.clone(),
                files,
            }));
            self.save_pi(s, pending)?;
            for (index, (path, before, after)) in writes.iter().enumerate() {
                #[cfg(test)]
                if CUT.get() == Some(index) {
                    return Err(AppError::new(code::IO, "fixture: cut off"));
                }
                if let Err(failure) = put(path, before.as_deref(), after.as_deref()) {
                    // What was written goes back; a file changed since stays.
                    let restored = writes[..index].iter().rev().all(|(path, before, after)| {
                        put(path, after.as_deref(), before.as_deref()).is_ok()
                    });
                    if restored {
                        let mut kept = s.store.pi.clone();
                        kept.pending = None;
                        let _ = self.save_pi(s, kept);
                    }
                    return Err(failure);
                }
            }
            #[cfg(test)]
            if CUT.get() == Some(writes.len()) {
                return Err(AppError::new(code::IO, "fixture: cut off"));
            }
        }
        if s.store.pi != next {
            self.save_pi(s, next)?;
        }
        Ok(())
    }
    /// Finishes a change that was cut off. The caller holds the lock on
    /// `settings.json`.
    pub(super) fn settle_pi(&self, s: &mut Inner) -> Result<()> {
        let Some(pending) = s.store.pi.pending.clone() else {
            return Ok(());
        };
        if let Some(home) = s.store.pi.home.clone() {
            for (name, step) in &pending.files {
                let path = home.join(name);
                let current = read(&path)?;
                if revision(current.as_deref()) != step.before {
                    continue;
                }
                // Not written yet: written now, where it still comes out as planned.
                if let Ok(after) = apply(&step.edit, current.as_deref()) {
                    if revision(after.as_deref()) == step.after {
                        put(&path, current.as_deref(), after.as_deref())?;
                    }
                }
            }
        }
        self.save_pi(s, pending.next)
    }
    /// The lock on `settings.json` in `home`, or else the directory last
    /// written, that a change of pi's files takes: always where `settings`
    /// is touched, else only to finish one cut off.
    pub(super) fn pi_guard(&self, home: Option<&Path>, settings: bool) -> Result<Option<DirLock>> {
        let home = {
            let s = self.0.inner.lock();
            if !settings && s.store.pi.pending.is_none() {
                return Ok(None);
            }
            home.map(Path::to_owned)
                .or_else(|| s.store.pi.home.clone())
                .or_else(|| s.home.clone())
        };
        home.map_or(Ok(None), |home| lock_settings(&home))
    }
    /// Takes pi's files over as the gateway starts: the node, and the
    /// default model the user asked for. A node changed outside is left as
    /// it is; someone else's node or login named `vela` stops the start.
    pub(super) fn take_over_pi(&self, s: &mut Inner, home: &Path, node: Node) -> Result<()> {
        self.settle_pi(s)?;
        if auth_conflict(storage::read_user_optional(&home.join(AUTH_FILE))?.as_deref()) {
            return Err(logged_in());
        }
        let raw = read(&home.join(MODELS_FILE))?;
        let doc = raw.as_deref().map(Models::parse).transpose()?;
        let mut next = s.store.pi.of(home);
        let found = doc.as_ref().and_then(Models::node);
        let mut edits = Vec::new();
        match node_state(found, next.node.as_ref(), false) {
            PiNodeState::Foreign => return Err(foreign()),
            PiNodeState::Modified => {}
            PiNodeState::Absent | PiNodeState::Managed => {
                next.created |= raw.is_none();
                if found != Some(&node.value()) {
                    edits.push((
                        MODELS_FILE,
                        raw.clone(),
                        FileEdit::Node {
                            node: Some(node.clone()),
                            made: false,
                        },
                    ));
                }
                next.node = Some(node);
            }
        }
        if let Some(model) = next.default_model.clone() {
            let raw = read(&home.join(SETTINGS_FILE))?;
            let settings = Settings::parse(raw.as_deref())?;
            let (edit, applied) = default_edit(&settings, next.default.as_ref(), &model);
            edits.push((SETTINGS_FILE, raw, edit));
            next.default = Some(applied);
        }
        self.commit_pi(s, home, edits, next)
    }
    /// Takes the gateway's node and default model back out of pi's files,
    /// each only where it is still as written.
    pub(super) fn release_pi(&self, s: &mut Inner) -> Result<()> {
        self.settle_pi(s)?;
        let written = s.store.pi.clone();
        let Some(home) = written.home.clone() else {
            return Ok(());
        };
        let mut next = Snapshot {
            home: Some(home.clone()),
            default_model: written.default_model.clone(),
            ..Snapshot::default()
        };
        let mut edits = Vec::new();
        let mut failure = None;
        if let Some(node) = &written.node {
            match read(&home.join(MODELS_FILE)).and_then(|raw| {
                let doc = raw.as_deref().map(Models::parse).transpose()?;
                Ok((doc.and_then(|doc| doc.node().cloned()), raw))
            }) {
                Ok((found, raw)) => {
                    if found == Some(node.value()) {
                        edits.push((
                            MODELS_FILE,
                            raw,
                            FileEdit::Node {
                                node: None,
                                made: written.created,
                            },
                        ));
                    }
                }
                // Kept, to be taken out once the file can be read.
                Err(error) => {
                    (next.node, next.created) = (written.node.clone(), written.created);
                    failure = Some(error);
                }
            }
        }
        if let Some(applied) = &written.default {
            match read(&home.join(SETTINGS_FILE))
                .and_then(|raw| Ok((Settings::parse(raw.as_deref())?, raw)))
            {
                Ok((settings, raw)) => match restore_edit(&settings, applied) {
                    Some(edit) => edits.push((SETTINGS_FILE, raw, edit)),
                    // Changed outside: the user chose another default.
                    None => next.default_model = None,
                },
                Err(error) => {
                    next.default = written.default.clone();
                    failure = failure.or(Some(error));
                }
            }
        }
        self.commit_pi(s, &home, edits, next)?;
        failure.map_or(Ok(()), Err)
    }
    /// Brings the node up to what the gateway serves now. A node changed
    /// outside is left alone. Answers whether the file was written.
    pub(in crate::gateway) fn sync_pi(&self) -> Result<bool> {
        if !self.0.inner.lock().running {
            return Ok(false);
        }
        let port = self.try_listener_view()?.port;
        let models = self.pi_models(port)?;
        let _settings = self.pi_guard(None, false)?;
        let mut s = self.0.inner.lock();
        if !s.running {
            return Ok(false);
        }
        self.settle_pi(&mut s)?;
        let (Some(home), Some(written)) = (s.store.pi.home.clone(), s.store.pi.node.clone()) else {
            return Ok(false);
        };
        let node = Node::new(port, &s.store.local_token, models);
        if node == written {
            return Ok(false);
        }
        let raw = read(&home.join(MODELS_FILE))?;
        let found = raw.as_deref().map(Models::parse).transpose()?;
        if found.as_ref().and_then(Models::node) != Some(&written.value()) {
            return Ok(false);
        }
        let next = Snapshot {
            node: Some(node.clone()),
            ..s.store.pi.clone()
        };
        let edit = FileEdit::Node {
            node: Some(node),
            made: false,
        };
        self.commit_pi(&mut s, &home, vec![(MODELS_FILE, raw, edit)], next)?;
        Ok(true)
    }
    /// Writes the node again over what was changed outside, once the user
    /// says so.
    pub(in crate::gateway) fn rewrite_pi_node(&self, expected: &str) -> Result<View> {
        if !self.0.inner.lock().running {
            return Err(AppError::new(code::GATEWAY_STOPPED, "请先启用 pi 网关"));
        }
        let port = self.try_listener_view()?.port;
        let models = self.pi_models(port)?;
        let _settings = self.pi_guard(None, false)?;
        {
            let mut s = self.0.inner.lock();
            if self.view_revision(&s)? != expected {
                return Err(AppError::new(code::CONFLICT, "网关设置已变化，请重试"));
            }
            if !s.running {
                return Err(AppError::new(code::GATEWAY_STOPPED, "请先启用 pi 网关"));
            }
            self.settle_pi(&mut s)?;
            let home = s
                .store
                .pi
                .home
                .clone()
                .ok_or_else(|| AppError::new(code::GATEWAY_STOPPED, "请先启用 pi 网关"))?;
            let raw = read(&home.join(MODELS_FILE))?;
            let doc = raw.as_deref().map(Models::parse).transpose()?;
            let found = doc.as_ref().and_then(Models::node);
            if node_state(found, s.store.pi.node.as_ref(), true) != PiNodeState::Modified {
                return Err(AppError::new(
                    code::STATE,
                    "vela 节点未被外部修改，无需重新写入",
                ));
            }
            let node = Node::new(port, &s.store.local_token, models);
            let next = Snapshot {
                node: Some(node.clone()),
                created: s.store.pi.created || raw.is_none(),
                ..s.store.pi.clone()
            };
            let edit = FileEdit::Node {
                node: Some(node),
                made: false,
            };
            self.commit_pi(&mut s, &home, vec![(MODELS_FILE, raw, edit)], next)?;
        }
        self.0.registry.changed();
        self.try_view()
    }
    /// Makes `model` of the node pi's default, or with none puts back what
    /// the default replaced.
    pub(in crate::gateway) fn set_pi_default(
        &self,
        model: Option<&str>,
        expected: &str,
    ) -> Result<View> {
        let _settings = self.pi_guard(None, true)?;
        {
            let mut s = self.0.inner.lock();
            if self.view_revision(&s)? != expected {
                return Err(AppError::new(code::CONFLICT, "网关设置已变化，请重试"));
            }
            if !s.running {
                return Err(AppError::new(code::GATEWAY_STOPPED, "请先启用 pi 网关"));
            }
            self.settle_pi(&mut s)?;
            let written = s.store.pi.clone();
            let Some(home) = written.home.clone() else {
                return Err(AppError::new(code::GATEWAY_STOPPED, "请先启用 pi 网关"));
            };
            let raw = read(&home.join(SETTINGS_FILE))?;
            let settings = Settings::parse(raw.as_deref())?;
            let mut next = written.clone();
            let mut edits = Vec::new();
            match model {
                Some(model) => {
                    if !written
                        .node
                        .as_ref()
                        .is_some_and(|node| node.models.iter().any(|m| m.id == model))
                    {
                        return Err(AppError::new(
                            code::MODELS,
                            "vela 节点中没有该模型，请刷新后重试",
                        ));
                    }
                    let (edit, applied) = default_edit(&settings, written.default.as_ref(), model);
                    edits.push((SETTINGS_FILE, raw, edit));
                    (next.default_model, next.default) = (Some(model.into()), Some(applied));
                }
                None => {
                    if let Some(edit) = written
                        .default
                        .as_ref()
                        .and_then(|applied| restore_edit(&settings, applied))
                    {
                        edits.push((SETTINGS_FILE, raw, edit));
                    }
                    (next.default_model, next.default) = (None, None);
                }
            }
            self.commit_pi(&mut s, &home, edits, next)?;
        }
        self.0.registry.changed();
        self.try_view()
    }
}

/// The node found in `models.json` and whether it holds a block comment.
fn models_found(raw: Option<Vec<u8>>) -> Result<(Option<Value>, bool)> {
    let Some(raw) = raw else {
        return Ok((None, false));
    };
    let text = String::from_utf8(raw)
        .map_err(|_| AppError::new(code::CONFIG, "pi 的 models.json 不是 UTF-8 文本"))?;
    let doc = Models::parse(&text)?;
    Ok((doc.node().cloned(), doc.block_comments))
}
/// `defaultProvider` and `defaultModel`, where `settings.json` can be read.
fn defaults(raw: Option<Vec<u8>>) -> Option<(Option<Value>, Option<Value>)> {
    let settings = Settings::parse(Some(&String::from_utf8(raw?).ok()?)).ok()?;
    Some((
        settings.get(PROVIDER).cloned(),
        settings.get(MODEL).cloned(),
    ))
}

impl Gateway {
    /// pi's part of the view, read from pi's files in `home` with no lock of
    /// the gateway's held; and a warning where `models.json` cannot be read.
    pub(in crate::gateway) fn read_pi_view(
        &self,
        home: &Path,
        written: &Snapshot,
        running: bool,
    ) -> (PiGatewayInfo, Option<String>) {
        let (models, auth_conflict, defaults) = {
            let mut cache = self.0.view_config_cache.lock();
            let cache = &mut *cache;
            (
                cache
                    .pi_models
                    .read_user(&home.join(MODELS_FILE), models_found)
                    .and_then(|found| (*found).clone()),
                cache
                    .pi_auth
                    .read_user(&home.join(AUTH_FILE), |raw| auth_conflict(raw.as_deref()))
                    .is_ok_and(|conflict| *conflict),
                cache
                    .pi_settings
                    .read_user(&home.join(SETTINGS_FILE), defaults)
                    .ok()
                    .and_then(|defaults| (*defaults).clone()),
            )
        };
        let written = written.of(home);
        let (found, block_comments, warning) = match &models {
            Ok((found, blocks)) => (found.as_ref(), *blocks, None),
            Err(error) => (None, false, Some(error.message.clone())),
        };
        let info = PiGatewayInfo {
            node: node_state(found, written.node.as_ref(), running),
            auth_conflict,
            models: written
                .node
                .iter()
                .flat_map(|node| &node.models)
                .map(|model| PiNodeModel {
                    id: model.id.clone(),
                    protocol: nodes::protocol(&model.api).unwrap_or_default(),
                })
                .collect(),
            default_model: written
                .default
                .as_ref()
                .map(|applied| applied.model.clone())
                .or(written.default_model.clone()),
            default_modified: written.default.as_ref().is_some_and(|applied| {
                defaults.as_ref().is_some_and(|(provider, model)| {
                    provider.as_ref() != Some(&Value::from(document::NODE))
                        || model.as_ref() != Some(&Value::from(applied.model.as_str()))
                })
            }),
            block_comments,
            version: crate::pi_version::version(),
        };
        (info, warning)
    }
}

#[cfg(test)]
thread_local! {
    /// Where a change in a test stops as if Vela had gone: before the file
    /// of that index is written.
    static CUT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// What a test changes in pi's files once a change has read them and
    /// before it writes them.
    static MEANWHILE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod change_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scope_takes_in_a_model_as_pi_s_patterns_do() {
        for (scope, model, covered) in [
            (vec!["vela/*"], "m", true),
            (vec!["VELA/M"], "m", true),
            (vec!["anthropic/*"], "m", false),
            (vec!["*"], "m", true),
            (vec!["*"], "a/b", false),
            (vec!["*/m"], "m", true),
            (vec!["vela/m?"], "m1", true),
            (vec!["vela/m?"], "m", false),
            (vec!["m"], "m", true),
            (vec!["x", "vela/*m*"], "some-model", true),
        ] {
            assert_eq!(covers(&scope, model), covered, "{scope:?} {model}");
        }
    }
}
