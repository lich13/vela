//! The settings that send DSH's two web tools through the gateway. A tool has
//! three keys across two plugins; they are written together or not at all,
//! and taken back together. A key the user set is never written over.
use super::*;
use crate::gateway::model::{Delegated, Store};

/// The plugin that picks which provider serves a search and which a page.
pub(super) const WEB: &str = "web";
/// The plugin that asks DeepSeek's tool endpoints, at its own address or one
/// it is given.
pub(super) const WEB_API: &str = "web-deepseek-api";
const ROWS: [&str; 2] = [WEB_API, WEB];

/// How one of the two tools stands in a profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// No provider takes the tool, so nothing is written for it.
    #[default]
    Idle,
    /// The profile sends the tool to the gateway.
    Managed,
    /// One of the tool's settings is the user's own: none of them is touched.
    Conflict,
    /// A bundle of the profile switches the tool's plugins off, or
    /// configures them in a way that cannot be read as it is written.
    Unsupported,
}
impl State {
    /// The one that says most of several profiles.
    fn rank(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Managed => 1,
            Self::Unsupported => 2,
            Self::Conflict => 3,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Search,
    Fetch,
}
impl Tool {
    const ALL: [Self; 2] = [Self::Search, Self::Fetch];
    /// The plugin and key of each setting: the address, the reference to its
    /// key, and the provider picked.
    fn keys(self) -> [(&'static str, &'static str); 3] {
        match self {
            Self::Search => [
                (WEB_API, "searchBaseURL"),
                (WEB_API, "searchApiKeyEnv"),
                (WEB, "searchProvider"),
            ],
            Self::Fetch => [
                (WEB_API, "fetchBaseURL"),
                (WEB_API, "fetchApiKeyEnv"),
                (WEB, "fetchProvider"),
            ],
        }
    }
    /// What the gateway writes for them while it listens on `port`.
    fn values(self, port: u16) -> [String; 3] {
        [
            format!("http://127.0.0.1:{port}/v1/tools"),
            KEY.into(),
            match self {
                Self::Search => "deepseek-search-api",
                Self::Fetch => "deepseek-fetch-api",
            }
            .into(),
        ]
    }
}

/// Which of the two tools some provider takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::gateway) struct Wanted {
    pub search: bool,
    pub fetch: bool,
}
impl Wanted {
    fn of(self, tool: Tool) -> bool {
        match tool {
            Tool::Search => self.search,
            Tool::Fetch => self.fetch,
        }
    }
}
/// The tools a request would find a taker for: a provider of the queue, or
/// in manual mode the one chosen or one that only takes requests over, that
/// is not set never to serve the tool. What a provider was seen not to serve
/// is passing, and leaves the profiles as they are.
pub(in crate::gateway) fn wanted(store: &Store) -> Wanted {
    let taken = |kind| {
        store.providers.iter().any(|p| {
            store.serves(p)
                && store
                    .delegates
                    .get(&p.id)
                    .is_some_and(|delegate| delegate.takes(kind).is_some())
                && crate::gateway::ability::configured_admits(
                    p,
                    crate::gateway::ability::Needs::of_tool(Some(kind)),
                )
        })
    };
    Wanted {
        search: taken(Delegated::WebSearch),
        fetch: taken(Delegated::WebFetch),
    }
}
impl Wanted {
    /// The tools one profile is to send to the gateway: those with a taker,
    /// while the profile's sessions start with the gateway's route. One that
    /// starts them elsewhere asks whoever serves it there for its searches
    /// and pages as well, as it did before it was attached.
    pub(super) fn of_profile(self, routed: bool) -> Self {
        if routed {
            self
        } else {
            Self::default()
        }
    }
}
/// What an attached profile is to send to the gateway, where it is not as
/// the tools `taken` and its own default want it: a tool to send with
/// nothing settled for it, or one not to send whose settings were not taken
/// back. `None` where it stands as wanted.
pub(super) fn due(taken: Wanted, profile: &ProfileSnapshot, home: &Path) -> Option<Wanted> {
    let settled = |tool: &Tool| profile.web.group(*tool).state != State::Idle;
    // Nothing taken and nothing settled is in order wherever the sessions
    // start, and no file is read to say so.
    if Tool::ALL
        .iter()
        .all(|tool| !taken.of(*tool) && !settled(tool))
    {
        return None;
    }
    // A profile that cannot be read is taken to stand as it was left.
    let routed = routed(home, &profile.options.profile).unwrap_or(profile.options.make_default);
    let wanted = taken.of_profile(routed);
    Tool::ALL
        .iter()
        .any(|tool| wanted.of(*tool) != settled(tool))
        .then_some(wanted)
}
/// Whether any attached profile is not as the store's providers and its own
/// default want it.
pub(in crate::gateway) fn stale(store: &Store, home: &Path) -> bool {
    let taken = wanted(store);
    store.dsh.as_ref().is_some_and(|snapshot| {
        let profiles = snapshot.entries();
        let mut attached = profiles.values().filter(|p| p.active);
        attached.any(|p| due(taken, p, home).is_some())
    })
}

/// One setting the gateway wrote, and what the plugin's config held for it
/// before.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Written {
    row: String,
    key: String,
    value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before: Option<String>,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Group {
    state: State,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    written: Vec<Written>,
}
/// What the gateway added to the patch to have somewhere to write.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Made {
    Row,
    Config,
}
/// The two tools of one profile, as the gateway last left them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Tools {
    search: Group,
    fetch: Group,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    made: BTreeMap<String, Made>,
}
impl Tools {
    pub(super) fn untouched(&self) -> bool {
        *self == Self::default()
    }
    fn group(&self, tool: Tool) -> &Group {
        match tool {
            Tool::Search => &self.search,
            Tool::Fetch => &self.fetch,
        }
    }
    fn group_mut(&mut self, tool: Tool) -> &mut Group {
        match tool {
            Tool::Search => &mut self.search,
            Tool::Fetch => &mut self.fetch,
        }
    }
}

/// How the two tools stand in the attached profiles, for the client's page.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub search: State,
    pub fetch: State,
    pub profiles: Vec<ProfileView>,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileView {
    pub profile: String,
    pub search: State,
    pub fetch: State,
}
/// `None` while no profile is attached.
pub(in crate::gateway) fn view(snapshot: Option<&Snapshot>) -> Option<View> {
    let profiles: Vec<_> = snapshot?
        .entries()
        .into_values()
        .filter(|p| p.active)
        .map(|p| ProfileView {
            profile: p.options.profile,
            search: p.web.search.state,
            fetch: p.web.fetch.state,
        })
        .collect();
    if profiles.is_empty() {
        return None;
    }
    let most = |state: fn(&ProfileView) -> State| {
        profiles
            .iter()
            .map(state)
            .max_by_key(|state| state.rank())
            .unwrap_or_default()
    };
    Some(View {
        search: most(|p| p.search),
        fetch: most(|p| p.fetch),
        profiles,
    })
}

/// What DSH ships for a plugin's config. A desktop install keeps its bundles
/// inside its own archive, where they cannot be read: there the two plugins
/// are taken to be as shipped.
fn shipped(id: &str) -> Option<Mapping> {
    (id == WEB)
        .then(|| yaml("fetchProvider: http\n").ok()?.as_mapping())
        .flatten()
}
/// The config a plugin has before the profile's own patch says anything, or
/// `Unsupported` where a bundle rules the plugin out.
fn inherited(input: &Input, id: &str) -> std::result::Result<Option<Mapping>, State> {
    match input.web.get(id) {
        Some(bundled) if bundled.blocked => Err(State::Unsupported),
        Some(bundled) => Ok(bundled.config.clone()),
        None => Ok(shipped(id)),
    }
}
/// What the profile's bundles say of one of the two plugins.
#[derive(Default)]
pub(super) struct Inherited {
    config: Option<Mapping>,
    /// Switched off, or configured in a way that cannot be read as written.
    blocked: bool,
}
impl Inherited {
    pub(super) fn layer(&mut self, row: &Mapping) {
        if row
            .get("disabled")
            .is_some_and(|v| v.to_bool() != Some(false))
        {
            self.blocked = true;
        }
        if row.contains_key("config") {
            match row.get_mapping("config") {
                Some(config) => self.config = Some(config),
                None => self.blocked = true,
            }
        }
    }
}

/// A plugin's row in the profile's own patch.
enum Row {
    Absent,
    Plain(Mapping),
    /// More than one row, a row among inserted ones, a plugin switched off,
    /// or a config that is no plain mapping: the user's to sort out.
    Irregular,
}
fn row(seq: &Sequence, id: &str) -> Row {
    match find_row(seq, id) {
        Err(_) => Row::Irregular,
        Ok(None) => Row::Absent,
        Ok(Some((_, row))) => {
            let off = row
                .get("disabled")
                .is_some_and(|v| v.to_bool() != Some(false));
            if off || (row.contains_key("config") && row.get_mapping("config").is_none()) {
                Row::Irregular
            } else {
                Row::Plain(row)
            }
        }
    }
}
#[derive(Clone, PartialEq)]
enum Held {
    Nothing,
    Text(String),
    /// Anything that is no plain string.
    Other,
}
fn held(config: Option<&Mapping>, key: &str) -> Held {
    let Some(node) = config.and_then(|config| config.get(key)) else {
        return Held::Nothing;
    };
    match node.as_scalar() {
        Some(scalar) if scalar.is_null() => Held::Nothing,
        Some(scalar) => Held::Text(scalar.as_string()),
        None => Held::Other,
    }
}
/// What the patch itself holds for a key, whatever the bundles say. A row
/// switched off is nothing to write to, but still holds what was written
/// there: switched on again it would send the tool wherever that says.
fn standing(seq: &Sequence, id: &str, key: &str) -> Held {
    match find_row(seq, id) {
        Ok(Some((_, row))) => held(row.get_mapping("config").as_ref(), key),
        _ => Held::Nothing,
    }
}
/// Whether a layer above the profile's own patch says anything of the two
/// plugins. Such a layer replaces what the patch says, and is the user's.
fn overridden(input: &Input) -> bool {
    let raw = |change: &Option<Change>| change.as_ref().and_then(|c| c.before.clone());
    let patch = raw(&input.home_patch).is_some_and(|raw| match sequence(&raw) {
        Ok(seq) => ROWS
            .iter()
            .any(|id| !matches!(find_row(&seq, id), Ok(None))),
        Err(_) => true,
    });
    let settings = raw(&input.settings).is_some_and(|raw| {
        match yaml(&raw).ok().and_then(|doc| doc.as_mapping()) {
            Some(root) => ROWS.iter().any(|id| root.contains_key(*id)),
            None => true,
        }
    });
    patch || settings
}

/// What to write for `tool`, or why not. `kept` are the settings the gateway
/// wrote before that still stand: each is read as what it replaced, so that
/// only the user's own settings decide.
fn decide(
    tool: Tool,
    port: u16,
    seq: &Sequence,
    input: &Input,
    kept: &[&Written],
) -> std::result::Result<Vec<Written>, State> {
    let mut writes = vec![];
    for ((id, key), value) in tool.keys().into_iter().zip(tool.values(port)) {
        let own = match row(seq, id) {
            Row::Irregular => return Err(State::Conflict),
            Row::Absent => None,
            Row::Plain(row) => row.get_mapping("config"),
        };
        let default = held(inherited(input, id)?.as_ref(), key);
        let current = match kept.iter().find(|w| w.row == id && w.key == key) {
            Some(written) => written.before.clone().map_or(Held::Nothing, Held::Text),
            None if own.is_some() => held(own.as_ref(), key),
            None => default.clone(),
        };
        // The provider picked is put back as it was. An address or a key
        // reference is written only where there was none.
        let picked = id == WEB;
        let before = match current {
            Held::Nothing => None,
            Held::Text(text) if text == value => picked.then_some(text),
            Held::Text(text) if text.is_empty() => None,
            Held::Text(text) if picked && default == Held::Text(text.clone()) => Some(text),
            Held::Text(_) | Held::Other => return Err(State::Conflict),
        };
        writes.push(Written {
            row: id.into(),
            key: key.into(),
            value,
            before,
        });
    }
    Ok(writes)
}
fn write(
    seq: &Sequence,
    input: &Input,
    writes: &[Written],
    made: &mut BTreeMap<String, Made>,
) -> Result<()> {
    for written in writes {
        let (_, row) = find_row(seq, &written.row)?.ok_or_else(unwritable)?;
        if !row.contains_key("config") {
            // A config in the patch replaces the plugin's whole config, so
            // what the plugin had is said again. With nothing to say,
            // `mapping` makes it in the row's layout.
            if let Some(inherited) = inherited(input, &written.row).ok().flatten() {
                row.set("config", inherited);
            }
            made.entry(written.row.clone()).or_insert(Made::Config);
        }
        let config = mapping(&row, "config")?;
        if held(Some(&config), &written.key) != Held::Text(written.value.clone()) {
            config.set(written.key.as_str(), written.value.as_str());
        }
    }
    Ok(())
}
/// Puts back what the settings replaced, where they still hold what was
/// written.
fn take_back(seq: &Sequence, kept: &[&Written]) -> Result<()> {
    for written in kept {
        let Some((_, row)) = find_row(seq, &written.row)? else {
            continue;
        };
        let config = mapping(&row, "config")?;
        match &written.before {
            Some(before) => config.set(written.key.as_str(), before.as_str()),
            None => {
                config.remove(written.key.as_str());
            }
        }
    }
    Ok(())
}
/// Removes the rows and configs the gateway added, once they say no more
/// than the bundles do.
fn tidy(seq: &Sequence, input: &Input, made: &mut BTreeMap<String, Made>) {
    for (id, made) in std::mem::take(made) {
        let Ok(Some((index, row))) = find_row(seq, &id) else {
            continue;
        };
        if row.contains_key("config") {
            let Some(config) = row.get_mapping("config") else {
                continue;
            };
            let same = match inherited(input, &id).ok().flatten() {
                Some(inherited) => equal(
                    Some(YamlNode::Mapping(config)),
                    Some(YamlNode::Mapping(inherited)),
                ),
                None => config.keys().next().is_none(),
            };
            if !same {
                continue;
            }
            row.remove("config");
        }
        if made == Made::Row && row.keys().count() == 1 {
            seq.remove(index);
        }
    }
}
fn unwritable() -> AppError {
    error("无法生成有效 DSH 补丁，原文件未修改")
}

/// Brings the two tools of a profile's patch to what the store's providers
/// want, changing `seq` in place. `created` are the rows just added for it.
/// Returns how the tools stand now, and the rows a tool still needs: with
/// any of those missing that tool was not written.
pub(super) fn settle(
    seq: &Sequence,
    input: &Input,
    wanted: Wanted,
    previous: &Tools,
    port: u16,
    created: &[&'static str],
) -> Result<(Tools, Vec<&'static str>)> {
    let mut tools = Tools {
        made: previous.made.clone(),
        ..Default::default()
    };
    for id in created {
        tools.made.insert((*id).into(), Made::Row);
    }
    let overridden = overridden(input);
    let mut missing = vec![];
    for tool in Tool::ALL {
        let kept: Vec<_> = previous
            .group(tool)
            .written
            .iter()
            .filter(|w| standing(seq, &w.row, &w.key) == Held::Text(w.value.clone()))
            .collect();
        let decided = if !wanted.of(tool) {
            Err(State::Idle)
        } else if overridden {
            Err(State::Conflict)
        } else {
            decide(tool, port, seq, input, &kept)
        };
        match decided {
            Ok(writes) => {
                tools.group_mut(tool).state = State::Managed;
                let absent: Vec<_> = ROWS
                    .into_iter()
                    .filter(|id| matches!(row(seq, id), Row::Absent))
                    .collect();
                if absent.is_empty() {
                    write(seq, input, &writes, &mut tools.made)?;
                    tools.group_mut(tool).written = writes;
                }
                for id in absent {
                    if !missing.contains(&id) {
                        missing.push(id);
                    }
                }
            }
            Err(state) => {
                take_back(seq, &kept)?;
                tools.group_mut(tool).state = state;
            }
        }
    }
    if Tool::ALL
        .iter()
        .all(|tool| tools.group(*tool).state != State::Managed)
    {
        tidy(seq, input, &mut tools.made);
    }
    Ok((tools, missing))
}
/// The rows `settle` would need added to `raw` before it can write.
pub(super) fn rows_needed(
    raw: &str,
    input: &Input,
    wanted: Wanted,
    previous: &Tools,
    port: u16,
) -> Result<Vec<&'static str>> {
    let (_, seq) = patch_file(raw)?;
    // A patch written on one line is refused where its rows are added.
    if seq.is_flow_style() && !seq.is_empty() {
        return Ok(vec![]);
    }
    Ok(settle(&seq, input, wanted, previous, port, &[])?.1)
}

#[cfg(test)]
#[path = "web_tests.rs"]
mod tests;
/// Whether a patch as generated holds every setting recorded as written.
pub(super) fn holds(seq: &Sequence, tools: &Tools) -> bool {
    Tool::ALL.iter().all(|tool| {
        tools
            .group(*tool)
            .written
            .iter()
            .all(|w| standing(seq, &w.row, &w.key) == Held::Text(w.value.clone()))
    })
}
