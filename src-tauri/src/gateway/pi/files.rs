//! pi's takeover: the nodes in `models.json` and the default model in
//! `settings.json`, and what the store keeps of both.
//!
//! A change of pi's files first records in the store what each file held
//! and is to hold, then writes them one by one, then keeps what it wrote. A
//! change cut off in between is finished at the next start, stop or sync,
//! or when Vela opens again: a file that holds what it is to hold is done,
//! one that still holds what it held is written, and one that holds neither
//! was changed outside and is left as it is. However many nodes a change
//! puts in or takes out, each file is written once. pi-web-access's
//! `web-search.json` goes with the nodes, in the same change.
use super::document::{self, Models, Settings, MODEL, NODE, PROVIDER};
use super::links::PiLinkNode;
use super::models::{self as nodes, Node};
use super::web::{self, WebWish, Written};
use super::*;
use crate::locks::{DirLock, Terms};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeSet;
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
#[serde(rename_all = "camelCase", from = "SnapshotFile")]
pub struct Snapshot {
    /// pi's directory the files are in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::gateway) home: Option<PathBuf>,
    /// The nodes as last written, by name; none of a name while there is
    /// none of the gateway's under it.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(in crate::gateway) nodes: BTreeMap<String, Node>,
    /// `models.json` was made by the gateway, and goes once it holds nothing.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(in crate::gateway) created: bool,
    /// The model the user wants as pi's default, written whenever the
    /// gateway runs and its node is there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::gateway) default_model: Option<Chosen>,
    /// What was written into `settings.json` for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::gateway) default: Option<Applied>,
    /// What was written into pi-web-access's `web-search.json`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::gateway) web: Option<Written>,
    /// A change whose files are being written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::gateway) pending: Option<Box<Pending>>,
}
/// The snapshot as kept, before links too: the one node, `vela`, and the
/// default model named alone.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SnapshotFile {
    home: Option<PathBuf>,
    node: Option<Node>,
    nodes: BTreeMap<String, Node>,
    created: bool,
    default_model: Option<ChosenFile>,
    default: Option<Applied>,
    web: Option<Written>,
    pending: Option<Box<Pending>>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum ChosenFile {
    Model(String),
    Chosen(Chosen),
}
impl From<SnapshotFile> for Snapshot {
    fn from(file: SnapshotFile) -> Self {
        let mut nodes = file.nodes;
        if let Some(node) = file.node {
            nodes.entry(NODE.into()).or_insert(node);
        }
        Self {
            home: file.home,
            nodes,
            created: file.created,
            default_model: file.default_model.map(|chosen| match chosen {
                ChosenFile::Model(model) => Chosen {
                    provider: NODE.into(),
                    model,
                },
                ChosenFile::Chosen(chosen) => chosen,
            }),
            default: file.default,
            web: file.web,
            pending: file.pending,
        }
    }
}
impl Snapshot {
    pub(in crate::gateway) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
    /// What it holds of `home`; nothing of another directory but
    /// `web-search.json`, which is kept by its own path.
    pub(super) fn of(&self, home: &Path) -> Self {
        if self.home.as_deref() == Some(home) {
            Self {
                pending: None,
                ..self.clone()
            }
        } else {
            Self {
                home: Some(home.to_owned()),
                default_model: self.default_model.clone(),
                web: self.web.clone(),
                ..Self::default()
            }
        }
    }
}

/// A model of one of the gateway's nodes: the node's name, pi's provider,
/// and the model's id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chosen {
    pub(in crate::gateway) provider: String,
    pub(in crate::gateway) model: String,
}
fn own_node() -> String {
    NODE.into()
}

/// The default model as written into `settings.json`, and what the keys
/// held before, as the file spelled it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Applied {
    /// The node it is of; `vela` in what was written before links.
    #[serde(default = "own_node")]
    pub(in crate::gateway) provider: String,
    pub(in crate::gateway) model: String,
    pub(in crate::gateway) provider_before: Option<String>,
    pub(in crate::gateway) model_before: Option<String>,
    /// `<provider>/*` was added to the user's `enabledModels`.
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
    /// The node `vela` put in, or taken out, as changes before links were
    /// kept.
    Node { node: Option<Node>, made: bool },
    /// Each node named put in, or taken out; a file the gateway `made` goes
    /// once no more than an empty `providers` is left of it.
    Nodes {
        nodes: BTreeMap<String, Option<Node>>,
        made: bool,
    },
    /// Keys set to the JSON given, or taken out, then patterns added to or
    /// taken out of `enabledModels`: `vela/*` by `scope`, as changes before
    /// links were kept, then each of `scopes` in turn.
    Settings {
        keys: Vec<(String, Option<String>)>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<bool>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        scopes: Vec<(String, bool)>,
    },
    /// Keys of `web-search.json` set to the JSON given, or taken out; a file
    /// the gateway `made` goes once it holds nothing.
    Web {
        keys: Vec<(String, Option<String>)>,
        made: bool,
    },
}

pub(super) fn read(path: &Path) -> Result<Option<String>> {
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
/// The nodes put into `current`, or taken out of it, in turn; none where the
/// file is to go.
fn put_nodes<'a>(
    nodes: impl IntoIterator<Item = (&'a str, Option<&'a Node>)>,
    made: bool,
    current: Option<&str>,
) -> Result<Option<String>> {
    let mut text = current.map(str::to_owned);
    for (name, node) in nodes {
        text = match (node, text) {
            (Some(node), Some(text)) => Some(Models::parse(&text)?.with_node(name, node)?),
            (Some(node), None) => Some(document::fresh(name, node)),
            (None, Some(text)) => Some(Models::parse(&text)?.without(name)?.unwrap_or(text)),
            (None, None) => None,
        };
    }
    Ok(text.filter(|out| !(made && document::is_shell(out))))
}
/// `edit` done on `current`; none where the file is to go.
fn apply(edit: &FileEdit, current: Option<&str>) -> Result<Option<String>> {
    match edit {
        FileEdit::Node { node, made } => put_nodes([(NODE, node.as_ref())], *made, current),
        FileEdit::Nodes { nodes, made } => put_nodes(
            nodes
                .iter()
                .map(|(name, node)| (name.as_str(), node.as_ref())),
            *made,
            current,
        ),
        FileEdit::Settings {
            keys,
            scope,
            scopes,
        } => {
            let legacy = scope.map(|add| (document::scope(NODE), add));
            let patterns: Vec<_> = legacy.iter().chain(scopes).collect();
            if current.is_none()
                && keys.iter().all(|(_, v)| v.is_none())
                && !patterns.iter().any(|(_, add)| *add)
            {
                return Ok(None);
            }
            let mut settings = Settings::parse(current)?;
            for (key, value) in keys {
                settings = settings.with(key, value.as_deref())?;
            }
            for (pattern, add) in patterns {
                settings = if *add {
                    settings.with_pattern(pattern)?
                } else {
                    settings.without_pattern(pattern)?
                };
            }
            Ok(Some(settings.raw().to_owned()))
        }
        FileEdit::Web { keys, made } => web::apply(keys, *made, current),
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

/// What stands of a node: `found` in the file against what was `written`.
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
/// The logins of `auth.json` named as one of the gateway's nodes, which pi
/// takes over that node's key.
fn logins(raw: Option<&[u8]>) -> BTreeSet<String> {
    raw.and_then(|raw| serde_json::from_slice::<Value>(raw).ok())
        .and_then(|auth| {
            let auth = auth.as_object()?;
            Some(
                PI_NODES
                    .iter()
                    .filter(|name| auth.contains_key(**name))
                    .map(|name| (*name).to_owned())
                    .collect(),
            )
        })
        .unwrap_or_default()
}
fn default_changed(settings: &Settings, applied: &Applied) -> bool {
    settings.get(PROVIDER) != Some(&Value::from(applied.provider.as_str()))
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
fn covers(scope: &[&str], chosen: &Chosen) -> bool {
    let full = format!("{}/{}", chosen.provider, chosen.model);
    scope
        .iter()
        .any(|p| glob(p.as_bytes(), full.as_bytes()) || glob(p.as_bytes(), chosen.model.as_bytes()))
}
/// The edit that makes `chosen` pi's default. Values written before by the
/// gateway and still standing keep what the keys held before them; the
/// pattern added for another node before goes.
fn default_edit(
    settings: &Settings,
    applied: Option<&Applied>,
    chosen: &Chosen,
) -> (FileEdit, Applied) {
    let kept = applied.filter(|applied| !default_changed(settings, applied));
    let (provider_before, model_before) = match kept {
        Some(applied) => (
            applied.provider_before.clone(),
            applied.model_before.clone(),
        ),
        None => (settings.spelled(PROVIDER), settings.spelled(MODEL)),
    };
    let mut scopes = Vec::new();
    let mut scoped = false;
    if let Some(applied) = kept.filter(|applied| applied.scoped) {
        if applied.provider == chosen.provider {
            scoped = true;
        } else {
            scopes.push((document::scope(&applied.provider), false));
        }
    }
    let add = !scoped
        && settings
            .scope()
            .is_some_and(|scope| !scope.is_empty() && !covers(&scope, chosen));
    if add {
        scopes.push((document::scope(&chosen.provider), true));
    }
    let quoted = |text: &str| serde_json::to_string(text).expect("a string serializes");
    (
        FileEdit::Settings {
            keys: vec![
                (PROVIDER.into(), Some(quoted(&chosen.provider))),
                (MODEL.into(), Some(quoted(&chosen.model))),
            ],
            scope: None,
            scopes,
        },
        Applied {
            provider: chosen.provider.clone(),
            model: chosen.model.clone(),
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
        scope: None,
        scopes: if applied.scoped {
            vec![(document::scope(&applied.provider), false)]
        } else {
            vec![]
        },
    })
}
pub(in crate::gateway) fn foreign(node: &str) -> AppError {
    AppError::new(
        code::CONFLICT,
        &format!("pi 的 models.json 已有不是 Vela 写入的 {node} 节点，请改名或删除后再启用"),
    )
}
pub(in crate::gateway) fn logged_in(node: &str) -> AppError {
    AppError::new(
        code::CONFLICT,
        &format!(
            "pi 的 auth.json 已有名为 {node} 的登录，pi 会用它代替网关的 Key；请先在 pi 中退出该登录"
        ),
    )
}

/// How a change of the nodes treats one it finds not as written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::gateway) enum Mode {
    /// The gateway starts: a node gone from the file is written again, and
    /// the default model with the nodes. Someone else's `vela`, or a login
    /// in its place, keeps the gateway off.
    Start,
    /// What a node is to hold changed: one changed outside is left as it is.
    Sync,
    /// The user asked for the nodes changed outside to be written again.
    Rewrite,
}

/// What the user confirmed writing again: the nodes, the revision of
/// `models.json` as the view read it, and that of `web-search.json` where
/// it was confirmed too.
pub(in crate::gateway) struct Confirmed {
    pub(in crate::gateway) nodes: Vec<String>,
    pub(in crate::gateway) models: Option<String>,
    pub(in crate::gateway) web: Option<String>,
}

/// Why a node was left as it was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::gateway) enum Held {
    /// Someone else's is there under its name.
    Foreign,
    /// `auth.json` holds a login of its name, which pi takes over its key.
    LoggedIn,
    /// It was changed outside since it was written.
    Modified,
}
impl Held {
    pub(in crate::gateway) fn error(self, node: &str) -> AppError {
        match self {
            Self::Foreign => foreign(node),
            Self::LoggedIn => logged_in(node),
            Self::Modified => AppError::new(
                code::CONFLICT,
                &format!("{node} 节点已被外部修改，请先重新写入"),
            ),
        }
    }
}

impl Gateway {
    /// Keeps `pi` in the store, and on disk.
    fn save_pi(&self, s: &mut Inner, pi: Snapshot) -> Result<()> {
        let mut next = s.store.clone();
        // When each link's node was written goes with the nodes.
        next.pi_links.track(&pi.nodes, storage::now_ms());
        next.pi = pi;
        s.revision = next.persist(&self.0.data.join("gateway.json"), &s.revision)?;
        let editable = s.editable_mut();
        editable.store.pi = next.pi;
        editable.store.pi_links = next.pi_links;
        Ok(())
    }
    /// Writes `edits` into pi's files in `home` and keeps `next`. Each edit
    /// comes with its file as read when the gateway's part of it was found
    /// there: one changed since is not written, and the change fails. A file
    /// the edit leaves as it is is not written.
    pub(super) fn commit_pi(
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
    /// `edit` without the nodes of links whose key their gateway no longer
    /// has, and the names of those.
    fn unrevoked(&self, edit: &FileEdit) -> (FileEdit, Vec<String>) {
        let FileEdit::Nodes { nodes, made } = edit else {
            return (edit.clone(), vec![]);
        };
        let mut kept = BTreeMap::new();
        let mut revoked = Vec::new();
        for (name, node) in nodes {
            let held = |node: &Node| match pi_node_client(name).filter(|c| *c != ClientId::Pi) {
                Some(client) => self
                    .0
                    .registry
                    .keys_for(client, ClientId::Pi)
                    .iter()
                    .any(|token| nodes::escape(token) == node.api_key),
                None => true,
            };
            if node.as_ref().is_some_and(|node| !held(node)) {
                revoked.push(name.clone());
            } else {
                kept.insert(name.clone(), node.clone());
            }
        }
        (
            FileEdit::Nodes {
                nodes: kept,
                made: *made,
            },
            revoked,
        )
    }
    /// Finishes a change that was cut off. The caller holds the lock on
    /// `settings.json`. A link's node whose key was taken back meanwhile is
    /// not put in.
    pub(super) fn settle_pi(&self, s: &mut Inner) -> Result<()> {
        let Some(pending) = s.store.pi.pending.clone() else {
            return Ok(());
        };
        let mut next = pending.next;
        // Where the change was written, which a first start names alone.
        if let Some(home) = next.home.clone().or_else(|| s.store.pi.home.clone()) {
            for (name, step) in &pending.files {
                let path = home.join(name);
                let current = read(&path)?;
                if revision(current.as_deref()) != step.before {
                    continue;
                }
                if self.web_revoked(&step.edit, next.web.as_ref()) {
                    // A link's key taken back meanwhile: the file stays as
                    // it was, and so does what was kept of it.
                    next.web = s.store.pi.web.clone();
                    continue;
                }
                let (edit, revoked) = self.unrevoked(&step.edit);
                for name in &revoked {
                    next.nodes.remove(name);
                }
                // Not written yet: written now, where it still comes out as
                // planned, or as planned less the nodes of keys taken back.
                if let Ok(after) = apply(&edit, current.as_deref()) {
                    if !revoked.is_empty() || revision(after.as_deref()) == step.after {
                        put(&path, current.as_deref(), after.as_deref())?;
                    }
                }
            }
        }
        self.save_pi(s, next)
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
                .or_else(|| {
                    let pending = s.store.pi.pending.as_ref();
                    pending.and_then(|pending| pending.next.home.clone())
                })
                .or_else(|| s.store.pi.home.clone())
                .or_else(|| s.home.clone())
        };
        home.map_or(Ok(None), |home| lock_settings(&home))
    }
    /// Puts each node of `wanted` into `models.json`, or with none takes it
    /// out, each where it stands as written; nodes not named stay as they
    /// are. The default model goes with its node; as the gateway starts it
    /// is written with the nodes. `web-search.json` follows them as `web`
    /// has it. Answers the nodes left as they were found, and why.
    pub(in crate::gateway) fn align_pi(
        &self,
        s: &mut Inner,
        home: &Path,
        wanted: BTreeMap<String, Option<Node>>,
        mode: Mode,
        web: Mode,
    ) -> Result<Vec<(String, Held)>> {
        let logins = logins(storage::read_user_optional(&home.join(AUTH_FILE))?.as_deref());
        let raw = read(&home.join(MODELS_FILE))?;
        let doc = raw.as_deref().map(Models::parse).transpose()?;
        let mut next = s.store.pi.of(home);
        let mut put = BTreeMap::new();
        let mut held = Vec::new();
        let mut removed = BTreeSet::new();
        for (name, node) in wanted {
            let found = doc.as_ref().and_then(|doc| doc.node(&name));
            let Some(node) = node else {
                // Taken out where it stands as written; changed outside, it
                // is the gateway's no more either way.
                if let Some(written) = next.nodes.remove(&name) {
                    if found == Some(&written.value()) {
                        put.insert(name.clone(), None);
                    }
                    removed.insert(name);
                }
                continue;
            };
            // As the gateway starts, a node gone is written again; while it
            // runs, one gone was taken out outside.
            let state = node_state(found, next.nodes.get(&name), mode != Mode::Start);
            let why = if logins.contains(&name) && (name != NODE || mode == Mode::Start) {
                Some(Held::LoggedIn)
            } else {
                match state {
                    PiNodeState::Foreign => Some(Held::Foreign),
                    PiNodeState::Modified if mode != Mode::Rewrite => Some(Held::Modified),
                    _ => None,
                }
            };
            match why {
                Some(Held::Foreign | Held::LoggedIn) if name == NODE && mode == Mode::Start => {
                    return Err(why.unwrap().error(NODE));
                }
                Some(why) => held.push((name, why)),
                None => {
                    next.created |= raw.is_none();
                    if found != Some(&node.value()) {
                        put.insert(name.clone(), Some(node.clone()));
                    }
                    next.nodes.insert(name, node);
                }
            }
        }
        let mut edits = Vec::new();
        if !put.is_empty() {
            edits.push((
                MODELS_FILE,
                raw,
                FileEdit::Nodes {
                    nodes: put,
                    made: next.created,
                },
            ));
        }
        if let Some(chosen) = next.default_model.clone() {
            let gone = removed.contains(&chosen.provider);
            let start = mode == Mode::Start && next.nodes.contains_key(&chosen.provider);
            if gone || start {
                let raw = read(&home.join(SETTINGS_FILE))?;
                let settings = Settings::parse(raw.as_deref())?;
                if gone {
                    // The default went with its node: what it replaced comes
                    // back, and the wish goes with it.
                    if let Some(edit) = next
                        .default
                        .as_ref()
                        .and_then(|applied| restore_edit(&settings, applied))
                    {
                        edits.push((SETTINGS_FILE, raw, edit));
                    }
                    (next.default_model, next.default) = (None, None);
                } else {
                    let (edit, applied) = default_edit(&settings, next.default.as_ref(), &chosen);
                    edits.push((SETTINGS_FILE, raw, edit));
                    next.default = Some(applied);
                }
            }
        }
        // `web-search.json` follows the nodes. What keeps it as it is, a file
        // that cannot be read or keys changed outside, is its own alone, and
        // the view tells of it.
        let web = self.web_change(s, home, &next, web, true).ok().flatten();
        if let Some(web) = &web {
            next.web = web.plan.record.clone();
            if let Some(edit) = &web.plan.edit {
                edits.push((web.name.as_str(), web.raw.clone(), edit.clone()));
            }
        }
        self.commit_pi(s, home, edits, next)?;
        Ok(held)
    }
    /// Takes pi's files over as the gateway starts: `nodes`, and the default
    /// model the user asked for. A node changed outside is left as it is;
    /// someone else's node or login named `vela` stops the start, one named
    /// as a link's leaves that link's node out. Nodes written before and not
    /// among `nodes` go.
    pub(super) fn take_over_pi(
        &self,
        s: &mut Inner,
        home: &Path,
        nodes: BTreeMap<String, Node>,
    ) -> Result<Vec<(String, Held)>> {
        self.settle_pi(s)?;
        let mut wanted: BTreeMap<_, _> = s
            .store
            .pi
            .of(home)
            .nodes
            .into_keys()
            .map(|name| (name, None))
            .collect();
        wanted.extend(nodes.into_iter().map(|(name, node)| (name, Some(node))));
        self.align_pi(s, home, wanted, Mode::Start, Mode::Start)
    }
    /// Takes the gateway's nodes and default model back out of pi's files,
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
        if !written.nodes.is_empty() {
            match read(&home.join(MODELS_FILE)).and_then(|raw| {
                let doc = raw.as_deref().map(Models::parse).transpose()?;
                Ok((doc, raw))
            }) {
                Ok((doc, raw)) => {
                    let nodes: BTreeMap<_, _> = written
                        .nodes
                        .iter()
                        .filter(|(name, node)| {
                            doc.as_ref().and_then(|doc| doc.node(name)) == Some(&node.value())
                        })
                        .map(|(name, _)| (name.clone(), None))
                        .collect();
                    if !nodes.is_empty() {
                        edits.push((
                            MODELS_FILE,
                            raw,
                            FileEdit::Nodes {
                                nodes,
                                made: written.created,
                            },
                        ));
                    }
                }
                // Kept, to be taken out once the file can be read.
                Err(error) => {
                    (next.nodes, next.created) = (written.nodes.clone(), written.created);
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
        let web = match self.web_change(s, &home, &written, Mode::Sync, false) {
            Ok(web) => web,
            // Kept, to be put back once the file can be read.
            Err(error) => {
                next.web = written.web.clone();
                failure = failure.or(Some(error));
                None
            }
        };
        if let Some(web) = &web {
            if let Some(edit) = &web.plan.edit {
                edits.push((web.name.as_str(), web.raw.clone(), edit.clone()));
            }
        }
        self.commit_pi(s, &home, edits, next)?;
        failure.map_or(Ok(()), Err)
    }
    /// The nodes the gateway is to write now: its own, and one for each link
    /// whose gateway is there and has the link's key. Read with no lock of
    /// the gateway's held.
    pub(in crate::gateway) fn pi_nodes(&self, port: u16) -> Result<BTreeMap<String, Node>> {
        let models = self.pi_models(port)?;
        let token = self.0.inner.lock().store.local_token.clone();
        let mut out = self.link_nodes(port);
        out.insert(NODE.into(), Node::new(port, &token, models));
        Ok(out)
    }
    /// Brings the nodes up to what the gateways serve now. A node changed
    /// outside is left alone. Answers whether a file was written.
    pub(in crate::gateway) fn sync_pi(&self) -> Result<bool> {
        if !self.0.inner.lock().running {
            return Ok(false);
        }
        let port = self.try_listener_view()?.port;
        let nodes = self.pi_nodes(port)?;
        let _settings = self.pi_guard(None, false)?;
        let mut s = self.0.inner.lock();
        if !s.running {
            return Ok(false);
        }
        self.settle_pi(&mut s)?;
        let Some(home) = s.store.pi.home.clone() else {
            return Ok(false);
        };
        let before = s.store.pi.clone();
        // Only the nodes of links still on, with the key they were made with.
        let wanted = nodes
            .into_iter()
            .filter(|(name, node)| self.link_current(&s, name, node))
            .filter(|(name, node)| before.nodes.get(name) != Some(node))
            .map(|(name, node)| (name, Some(node)))
            .collect();
        self.align_pi(&mut s, &home, wanted, Mode::Sync, Mode::Sync)?;
        Ok(s.store.pi != before)
    }
    /// Writes the nodes again over what was changed outside, once the user
    /// says so. With what was `confirmed`, only that: another node or
    /// `web-search.json` changed outside since, or a file no longer as the
    /// view read it, is refused and nothing is written.
    pub(in crate::gateway) fn rewrite_pi_node(
        &self,
        expected: &str,
        confirmed: Option<Confirmed>,
    ) -> Result<View> {
        if !self.0.inner.lock().running {
            return Err(AppError::new(code::GATEWAY_STOPPED, "请先启用 pi 网关"));
        }
        let port = self.try_listener_view()?.port;
        let nodes = self.pi_nodes(port)?;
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
            let modified: BTreeMap<_, _> = nodes
                .into_iter()
                .filter(|(name, node)| self.link_current(&s, name, node))
                .filter(|(name, _)| {
                    node_state(
                        doc.as_ref().and_then(|doc| doc.node(name)),
                        s.store.pi.nodes.get(name),
                        true,
                    ) == PiNodeState::Modified
                })
                .map(|(name, node)| (name, Some(node)))
                .collect();
            let web = self
                .web_change(&s, &home, &s.store.pi.of(&home), Mode::Sync, true)
                .ok()
                .flatten()
                .filter(|web| web.plan.held);
            if modified.is_empty() && web.is_none() {
                return Err(AppError::new(code::STATE, "节点未被外部修改，无需重新写入"));
            }
            if let Some(confirmed) = &confirmed {
                let unconfirmed = modified.keys().any(|name| !confirmed.nodes.contains(name));
                let models_moved = !modified.is_empty()
                    && confirmed
                        .models
                        .as_ref()
                        .is_some_and(|seen| *seen != revision(raw.as_deref()));
                // Held back and not confirmed, or confirmed as another file.
                let web_moved = web.as_ref().is_some_and(|web| {
                    confirmed.web.as_deref() != Some(revision(web.raw.as_deref()).as_str())
                });
                if unconfirmed || models_moved || web_moved {
                    return Err(AppError::new(
                        code::CONFLICT,
                        "pi 的配置文件在确认期间又被外部修改，请重新确认",
                    ));
                }
            }
            // `web-search.json` is written over only where it is held back.
            let web = match web {
                Some(_) => Mode::Rewrite,
                None => Mode::Sync,
            };
            self.align_pi(&mut s, &home, modified, Mode::Rewrite, web)?;
        }
        self.0.registry.changed();
        self.try_view()
    }
    /// Makes `chosen`, a model of one of the gateway's nodes, pi's default,
    /// or with none puts back what the default replaced.
    pub(in crate::gateway) fn set_pi_default(
        &self,
        chosen: Option<Chosen>,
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
            match chosen {
                Some(chosen) => {
                    if !written
                        .nodes
                        .get(&chosen.provider)
                        .is_some_and(|node| node.models.iter().any(|m| m.id == chosen.model))
                    {
                        return Err(AppError::new(
                            code::MODELS,
                            &format!("{} 节点中没有该模型，请刷新后重试", chosen.provider),
                        ));
                    }
                    let (edit, applied) =
                        default_edit(&settings, written.default.as_ref(), &chosen);
                    edits.push((SETTINGS_FILE, raw, edit));
                    (next.default_model, next.default) = (Some(chosen), Some(applied));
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

/// The gateway's nodes found in `models.json`, by name, whether the file
/// holds a block comment, and its revision.
pub(in crate::gateway) type ModelsFound = Result<(BTreeMap<String, Value>, bool, String)>;
fn models_found(raw: Option<Vec<u8>>) -> ModelsFound {
    let Some(raw) = raw else {
        return Ok((BTreeMap::new(), false, revision(None)));
    };
    let text = String::from_utf8(raw)
        .map_err(|_| AppError::new(code::CONFIG, "pi 的 models.json 不是 UTF-8 文本"))?;
    let doc = Models::parse(&text)?;
    let found = PI_NODES
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), doc.node(name)?.clone())))
        .collect();
    Ok((found, doc.block_comments, revision(Some(&text))))
}
/// `defaultProvider` and `defaultModel`, where `settings.json` can be read,
/// and whether it names pi-web-access among pi's packages.
pub(in crate::gateway) type SettingsFound = (Option<(Option<Value>, Option<Value>)>, bool);
fn defaults(raw: Option<Vec<u8>>) -> SettingsFound {
    let Some(settings) = raw
        .and_then(|raw| String::from_utf8(raw).ok())
        .and_then(|raw| Settings::parse(Some(&raw)).ok())
    else {
        return (None, false);
    };
    (
        Some((
            settings.get(PROVIDER).cloned(),
            settings.get(MODEL).cloned(),
        )),
        web::packaged(&settings),
    )
}
/// The models written into `node`, in order.
fn node_models(node: Option<&Node>) -> Vec<PiNodeModel> {
    node.iter()
        .flat_map(|node| &node.models)
        .map(|model| PiNodeModel {
            id: model.id.clone(),
            protocol: nodes::protocol(&model.api).unwrap_or_default(),
        })
        .collect()
}

impl Gateway {
    /// pi's part of the view, read from pi's files in `home` with no lock of
    /// the gateway's held; and a warning where `models.json` cannot be read.
    pub(in crate::gateway) fn read_pi_view(
        &self,
        home: &Path,
        written: &Snapshot,
        links: &Links,
        wish: &WebWish,
        running: bool,
    ) -> (PiGatewayInfo, Option<String>) {
        let (models, logins, (defaults, packaged)) = {
            let mut cache = self.0.view_config_cache.lock();
            let cache = &mut *cache;
            (
                cache
                    .pi_models
                    .read_user(&home.join(MODELS_FILE), models_found)
                    .and_then(|found| (*found).clone()),
                cache
                    .pi_auth
                    .read_user(&home.join(AUTH_FILE), |raw| logins(raw.as_deref()))
                    .map(|logins| (*logins).clone())
                    .unwrap_or_default(),
                cache
                    .pi_settings
                    .read_user(&home.join(SETTINGS_FILE), defaults)
                    .map(|defaults| (*defaults).clone())
                    .unwrap_or_default(),
            )
        };
        let written = written.of(home);
        let (found, block_comments, models_revision, warning) = match &models {
            Ok((found, blocks, revision)) => (Some(found), *blocks, Some(revision.clone()), None),
            Err(error) => (None, false, None, Some(error.message.clone())),
        };
        let state = |name: &str| {
            node_state(
                found.and_then(|found| found.get(name)),
                written.nodes.get(name),
                running,
            )
        };
        let chosen = written
            .default
            .as_ref()
            .map(|applied| Chosen {
                provider: applied.provider.clone(),
                model: applied.model.clone(),
            })
            .or(written.default_model.clone());
        let info = PiGatewayInfo {
            node: state(NODE),
            auth_conflict: logins.contains(NODE),
            models: node_models(written.nodes.get(NODE)),
            default_provider: chosen.as_ref().map(|chosen| chosen.provider.clone()),
            default_model: chosen.map(|chosen| chosen.model),
            default_modified: written.default.as_ref().is_some_and(|applied| {
                defaults.as_ref().is_some_and(|(provider, model)| {
                    provider.as_ref() != Some(&Value::from(applied.provider.as_str()))
                        || model.as_ref() != Some(&Value::from(applied.model.as_str()))
                })
            }),
            block_comments,
            version: crate::pi_version::version(),
            links: self.links_view(links, |client| {
                let name = client.pi_node();
                PiLinkNode {
                    node: state(name),
                    auth_conflict: logins.contains(name),
                    models: node_models(written.nodes.get(name)),
                }
            }),
            web: self.web_view(home, &written, wish, links, running, packaged),
            models_revision,
        };
        (info, warning)
    }
}

#[cfg(test)]
thread_local! {
    /// Where a change in a test stops as if Vela had gone: before the file
    /// of that index is written.
    pub(in crate::gateway) static CUT: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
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
            let chosen = Chosen {
                provider: NODE.into(),
                model: model.into(),
            };
            assert_eq!(covers(&scope, &chosen), covered, "{scope:?} {model}");
        }
        // A link's node is matched by its own name.
        let chosen = Chosen {
            provider: "vela-codex".into(),
            model: "m".into(),
        };
        assert!(!covers(&["vela/*"], &chosen));
        assert!(covers(&["vela-codex/*"], &chosen));
    }

    #[test]
    fn a_snapshot_kept_before_links_reads_as_the_node_vela_and_its_default() {
        let node = nodes::Node::new(18_000, "gs_fixture", vec![]);
        let kept = serde_json::json!({
            "home": "/pi-home",
            "node": node.value(),
            "created": true,
            "defaultModel": "m-one",
            "default": {"model": "m-one", "providerBefore": null, "modelBefore": null, "scoped": true},
        });
        let snapshot: Snapshot = serde_json::from_value(kept).unwrap();
        assert_eq!(snapshot.nodes.get(NODE), Some(&node));
        assert_eq!(
            snapshot.default_model,
            Some(Chosen {
                provider: NODE.into(),
                model: "m-one".into()
            })
        );
        assert_eq!(snapshot.default.as_ref().unwrap().provider, NODE);
        assert!(snapshot.created);
        // Kept again, it is kept by name, and reads back as it is.
        let again = serde_json::to_value(&snapshot).unwrap();
        assert!(again.get("node").is_none());
        assert_eq!(
            again["defaultModel"],
            serde_json::json!({"provider": "vela", "model": "m-one"})
        );
        assert_eq!(serde_json::from_value::<Snapshot>(again).unwrap(), snapshot);
        // A change cut off before links is finished as it was planned.
        let edit: FileEdit = serde_json::from_value(serde_json::json!({
            "kind": "settings", "keys": [["defaultModel", "\"m\""]], "scope": true,
        }))
        .unwrap();
        let out = apply(&edit, Some("{\"enabledModels\": [\"a/*\"]}"))
            .unwrap()
            .unwrap();
        let out: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(out["enabledModels"], serde_json::json!(["a/*", "vela/*"]));
        assert_eq!(out["defaultModel"], "m");
    }
}
