use super::*;
use crate::gateway::{
    current::{self, Current, Kind},
    model::Store,
    takeover::Pair,
};

/// The route DSH starts new sessions with where no layer names another: the
/// one that sends DeepSeek an API key. A desktop install keeps its bundles
/// inside its own archive, where what they name cannot be read.
const SHIPPED: &str = "deepseek-official";
/// DSH's route for the DeepSeek account it is signed in with.
const ACCOUNT: &str = "deepseek-account";
/// The model plugin's own provider for DeepSeek, reached at DeepSeek's API
/// where its route gives no address.
pub(super) const BUILT_IN: &str = "deepseek";

/// The provider a profile's sessions start with, as `effective` read it: the
/// one its default's config names, or with no config in any layer the one
/// DSH ships with. A config that names none starts them nowhere that can be
/// told from here.
pub(super) fn default_provider(input: &Input) -> Option<String> {
    match input.configs.get(DEFAULT) {
        Some(config) if !config.is_empty() => string(config.get("provider")),
        _ => Some(SHIPPED.into()),
    }
}

pub(super) fn profiles(home: &Path) -> Result<Vec<String>> {
    let mut profiles = vec![];
    if home.join("profiles").is_dir() {
        for entry in std::fs::read_dir(home.join("profiles"))
            .map_err(storage::io_error)?
            .take(512)
        {
            let entry = entry.map_err(storage::io_error)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if profile_dir(home, &name).is_ok() {
                profiles.push(name);
            }
        }
    }
    profiles.sort();
    Ok(profiles)
}

pub(super) struct Selection {
    pub current: Current,
    pub pair: Pair,
    /// The provider chosen, where the default names one.
    pub provider: Option<String>,
    pub models: Vec<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileCurrent {
    pub profile: String,
    pub current: Current,
}
pub(in crate::gateway) fn profile_names(home: &Path) -> Vec<String> {
    profiles(home).unwrap_or_default()
}

pub(in crate::gateway) struct WatchedStatus {
    pub current: Current,
    /// Where each profile sends a new conversation.
    pub states: Vec<ProfileCurrent>,
    pub cacheable: bool,
    pub profiles: Vec<String>,
    pub paths: Vec<PathBuf>,
    pub envs: Vec<(String, Option<String>)>,
}

pub(in crate::gateway) fn watched_status(
    home: &Path,
    store: &Store,
    ports: &[u16],
    resolve: &impl Fn(&str) -> Option<String>,
) -> WatchedStatus {
    let mut cacheable = true;
    let mut paths = vec![
        home.join(".env"),
        home.join(".credentials.yaml"),
        home.join(PATCH),
        home.join("settings.yaml"),
    ];
    let mut envs = Vec::new();
    let names = match profiles(home) {
        Ok(names) => names,
        Err(e) => {
            return WatchedStatus {
                current: Current::unknown(&e.message),
                states: vec![],
                cacheable: false,
                profiles: vec![],
                paths,
                envs,
            }
        }
    };
    let selections: Vec<_> = names
        .iter()
        .cloned()
        .map(|profile| {
            let dir = home.join("profiles").join(&profile);
            paths.push(dir.join("package.json"));
            paths.push(dir.join(PATCH));
            let selection = effective(home, &profile).and_then(|effective| {
                let input = &effective.0;
                for (layer_path, _) in &input.layers {
                    if !paths.contains(layer_path) {
                        paths.push(layer_path.clone());
                    }
                }
                if let Some(pi) = input
                    .configs
                    .get(PI)
                    .and_then(|c| c.get_mapping("providers"))
                {
                    for (_, node) in pi.iter() {
                        if let Some(env_key) =
                            node.as_mapping().and_then(|m| string(m.get("apiKeyEnv")))
                        {
                            if !envs.iter().any(|(k, _)| k == &env_key) {
                                envs.push((env_key.clone(), resolve(&env_key)));
                            }
                        }
                    }
                }
                choose(effective, store, ports, resolve, None)
            });
            if selection.is_err() {
                cacheable = false;
            }
            (profile, selection)
        })
        .collect();
    WatchedStatus {
        current: combined_current(&selections),
        states: states(selections),
        cacheable,
        profiles: names,
        paths,
        envs,
    }
}
/// Each profile's own selection, one that cannot be read told as that.
fn states(selections: Vec<(String, Result<Selection>)>) -> Vec<ProfileCurrent> {
    selections
        .into_iter()
        .map(|(profile, selection)| ProfileCurrent {
            profile,
            current: selection
                .map(|s| s.current)
                .unwrap_or_else(|e| Current::unknown(&e.message)),
        })
        .collect()
}

pub fn status(
    home: &Path,
    store: &Store,
    ports: &[u16],
    resolve: &impl Fn(&str) -> Option<String>,
) -> (Current, Vec<ProfileCurrent>) {
    let profiles = match profiles(home) {
        Ok(profiles) => profiles,
        Err(e) => return (Current::unknown(&e.message), vec![]),
    };
    let selections: Vec<_> = profiles
        .into_iter()
        .map(|profile| {
            let selection = read_current(home, &profile, store, ports, resolve);
            (profile, selection)
        })
        .collect();
    (combined_current(&selections), states(selections))
}

pub(super) fn read_current(
    home: &Path,
    profile: &str,
    store: &Store,
    ports: &[u16],
    resolve: &impl Fn(&str) -> Option<String>,
) -> Result<Selection> {
    read_provider(home, profile, store, ports, resolve, None)
}

pub(super) fn effective(home: &Path, profile: &str) -> Result<(Input, String, bool)> {
    let mut input = Input::read(home, profile)?;
    let mut source = format!("profile {profile} · bundle");
    if let Some(raw) = input.patch.before.clone() {
        input.read_layer(&sequence(&raw)?, 0)?;
        source = format!("profile {profile}");
    }
    let before = input.configs.clone();
    if let Some(raw) = text(&home.join(PATCH))? {
        input.read_layer(&sequence(&raw)?, 0)?;
    }
    let overridden =
        [PI, DEFAULT]
            .iter()
            .any(|id| match (before.get(*id), input.configs.get(*id)) {
                (Some(a), Some(b)) => !equal(
                    Some(YamlNode::Mapping(a.clone())),
                    Some(YamlNode::Mapping(b.clone())),
                ),
                (None, None) => false,
                _ => true,
            });
    if overridden {
        source.push_str(" · home patch");
    }
    // Existing 0.1.x settings are an explicit persisted default; never create them.
    if let Some(raw) = text(&home.join("settings.yaml"))? {
        let doc = yaml(&raw)?;
        let root = doc
            .as_mapping()
            .ok_or_else(|| error("DSH settings 必须是 YAML 映射"))?;
        for id in [PI, DEFAULT] {
            if root.contains_key(id) {
                let value = root
                    .get_mapping(id)
                    .ok_or_else(|| error("DSH settings 模型配置无法静态解析"))?;
                input.configs.insert(id.into(), value);
                source.push_str(" · settings");
            }
        }
    }
    Ok((input, source, overridden))
}

pub(super) fn read_provider(
    home: &Path,
    profile: &str,
    store: &Store,
    ports: &[u16],
    resolve: &impl Fn(&str) -> Option<String>,
    selected: Option<&str>,
) -> Result<Selection> {
    choose(effective(home, profile)?, store, ports, resolve, selected)
}

/// The provider `selected`, or else the default one, of a profile as
/// `effective` reads it.
fn choose(
    (input, source, overridden): (Input, String, bool),
    store: &Store,
    ports: &[u16],
    resolve: &impl Fn(&str) -> Option<String>,
    selected: Option<&str>,
) -> Result<Selection> {
    let default = input.configs.get(DEFAULT);
    let provider = selected
        .map(str::to_owned)
        .or_else(|| default_provider(&input));
    let model = default
        .and_then(|d| string(d.get("model")))
        .and_then(|s| crate::events::safe_model(&s));
    let route = provider.as_deref().and_then(|provider| {
        let routes = input.configs.get(PI)?.get_mapping("providers")?;
        routes.get_mapping(provider)
    });
    let models = route
        .as_ref()
        .and_then(|r| r.get_sequence("models"))
        .map(|models| {
            models
                .values()
                .filter_map(|m| string(m.get("id")))
                .filter_map(|id| crate::events::safe_model(&id))
                .collect()
        })
        .unwrap_or_default();
    let mut warning = String::new();
    if overridden {
        warning = "home patch 覆盖了 profile 配置".into();
    }
    let mut selected_pair = Pair {
        base_url: None,
        token: None,
    };
    let protocol = route
        .as_ref()
        .and_then(|r| match string(r.get("api")).as_deref() {
            Some("openai-completions") => Some(Protocol::ChatCompletions),
            Some("openai-responses") => Some(Protocol::Responses),
            Some("anthropic-messages") => Some(Protocol::Messages),
            _ => None,
        });
    let provider_name = route
        .as_ref()
        .and_then(|r| string(r.get("displayName")))
        .or_else(|| provider.clone());
    let mut result = match (provider.as_deref(), route) {
        (None, _) => Current::unknown("DSH 默认模型配置未指定供应商，无法判断新会话的线路"),
        // DSH's two routes to DeepSeek itself are plugins of their own, not
        // routes of the model plugin's; the model plugin's own goes there
        // as well where nothing is said of it.
        (Some(SHIPPED | BUILT_IN), None) => Current::new(Kind::Official),
        (Some(ACCOUNT), None) => Current::new(Kind::OfficialAccount),
        (Some(_), None) => Current::unknown("DSH 所选供应商未在有效配置中定义"),
        (Some(provider), Some(route)) => {
            let base = string(route.get("baseURL"));
            // A route to DeepSeek's own API sends DeepSeek a key of its own,
            // whether or not that key can be read here and whoever else is
            // reached with it. One of the routes above that gives no address
            // goes there too.
            let official = match &base {
                Some(base) => crate::gateway::deepseek::official(base),
                None => matches!(provider, SHIPPED | BUILT_IN),
            };
            let credential = credentials(input.credentials.before.as_deref())?;
            let record = credential
                .get_mapping("records")
                .and_then(|r| r.get_mapping(format!("llm-pi-ai/{provider}")));
            let mut token = string(route.get("apiKey"));
            if token.is_none() {
                token = record
                    .as_ref()
                    .filter(|r| string(r.get("kind")).as_deref() == Some("api-key"))
                    .and_then(|r| string(r.get("key")));
            }
            if token.is_none() {
                if let Some(key) = string(route.get("apiKeyEnv")) {
                    token = credential
                        .get_mapping("refs")
                        .and_then(|r| string(r.get(&key)));
                    // A launch/project environment is not observable in another process.
                    // Preserve a known mismatch; warn when a launch/project environment
                    // could differ from the visible fallback.
                    if token.is_none() {
                        let fallback = resolve(&key).or_else(|| {
                            super::super::grok_import::environment(
                                input.environment.before.as_deref().unwrap_or(""),
                            )
                            .ok()
                            .and_then(|v| v.get(&key).cloned())
                        });
                        // Nothing is matched by the key of a route to DeepSeek.
                        if fallback.is_some() && !official {
                            warning.push('；');
                            warning.push_str(
                                "环境凭据匹配仅适用于当前可见环境，启动环境或项目可能覆盖",
                            );
                        }
                        token = fallback;
                    }
                }
            }
            let granted = record
                .as_ref()
                .is_some_and(|r| string(r.get("kind")).as_deref() == Some("grant"));
            if !granted {
                selected_pair = Pair {
                    base_url: base,
                    token,
                };
            }
            if official || (granted && provider == SHIPPED) {
                Current::new(Kind::Official)
            } else if granted {
                Current::unknown("DSH 选择了授权记录，无法静态确定访问凭据")
            } else {
                current::pair(ClientId::Dsh, &selected_pair, store, ports)
            }
        }
    };
    result.model = model;
    result.model_source = Some(source);
    result.warning = (!warning.is_empty()).then_some(warning);
    result.provider_name = provider_name.and_then(|name| crate::events::safe_message(&name));
    result.address = super::super::grok_import::safe_address(selected_pair.base_url.as_deref());
    result.protocol = protocol;
    Ok(Selection {
        current: result,
        pair: selected_pair,
        provider,
        models,
    })
}

fn combined_current(selections: &[(String, Result<Selection>)]) -> Current {
    let Some((_, initial)) = selections.first() else {
        return Current::unknown("尚无可用 DSH profile");
    };
    let initial = match initial {
        Ok(selection) => selection,
        Err(error) => return Current::unknown(&error.message),
    };
    let signature = |s: &Selection| {
        (
            s.pair.base_url.clone(),
            s.pair.token.clone(),
            s.provider.clone(),
            s.current.protocol,
        )
    };
    let mut result = initial.current.clone();
    let mut mixed = false;
    for (_, selection) in &selections[1..] {
        let selection = match selection {
            Ok(selection) => selection,
            Err(error) => return Current::unknown(&error.message),
        };
        let different = signature(initial) != signature(selection);
        let other = &selection.current;
        if matches!(result.state, Kind::Unknown { .. }) {
            return result;
        }
        if matches!(other.state, Kind::Unknown { .. }) {
            return other.clone();
        }
        if different || other.state != result.state {
            mixed = true;
        }
        if other.model != result.model {
            result.model = None;
        }
        if other
            .warning
            .as_ref()
            .is_some_and(|w| w.contains("home patch"))
        {
            result.warning = other.warning.clone();
        }
    }
    if mixed {
        result = Current::new(Kind::Mixed);
    }
    if selections.len() > 1 {
        result.model_source = Some(format!("{} 个 profile", selections.len()));
    }
    result
}

pub(super) fn profile_current(
    home: &Path,
    profile: &str,
    store: &Store,
    ports: &[u16],
    resolve: &impl Fn(&str) -> Option<String>,
) -> Current {
    read_current(home, profile, store, ports, resolve)
        .map(|selection| selection.current)
        .unwrap_or_else(|e| Current::unknown(&e.message))
}
