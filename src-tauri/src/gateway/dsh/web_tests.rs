//! The web tools' settings in a profile's patch: written whole, taken back
//! whole, and never over a setting of the user's own.
use super::*;
use std::fs;

const PORT: u16 = 43721;
const BASE: &str = "http://127.0.0.1:43721/v1/tools";
const PLUGINS: &str = "    - id: web\n      name: '@deepseek-ai/dsh-web'\n      config:\n        fetchProvider: http\n    - id: web-deepseek-api\n      name: '@deepseek-ai/dsh-web-deepseek-api'\n";

/// What a plugin's config holds for `key` in a patch.
fn setting(raw: &str, id: &str, key: &str) -> Option<String> {
    let (_, row) = find_row(&sequence(raw).unwrap(), id).unwrap()?;
    string(row.get_mapping("config")?.get(key))
}
fn has_row(raw: &str, id: &str) -> bool {
    find_row(&sequence(raw).unwrap(), id).unwrap().is_some()
}
/// Whether a tool is sent to the gateway. Its address and the reference to
/// the gateway's key are there together or not at all, and never without
/// the provider that uses them picked.
fn sent(raw: &str, tool: Tool, port: u16) -> bool {
    let held: Vec<_> = tool
        .keys()
        .into_iter()
        .zip(tool.values(port))
        .map(|((id, key), value)| setting(raw, id, key) == Some(value))
        .collect();
    assert_eq!(held[0], held[1], "a tool was written in part: {raw}");
    assert!(!held[0] || held[2], "a tool was written in part: {raw}");
    held[0]
}

/// A profile on disk and what the gateway last recorded of it.
struct Profile {
    dir: tempfile::TempDir,
    snapshot: Option<Snapshot>,
}
impl Profile {
    /// One whose bundle has the two plugins as DSH ships them, and whose own
    /// patch ends with `rows`.
    fn new(rows: &str) -> Self {
        let profile = Self::bare(rows);
        let bundle = profile
            .dir
            .path()
            .join("profiles/default/node_modules/fixture-bundle")
            .join(PATCH);
        let mut raw = fs::read_to_string(&bundle).unwrap();
        raw.push_str(PLUGINS);
        fs::write(&bundle, raw).unwrap();
        profile
    }
    /// One whose bundle says nothing of the two plugins.
    fn bare(rows: &str) -> Self {
        let profile = Self {
            dir: super::super::tests::fixture(),
            snapshot: None,
        };
        profile.write(&format!("{}{rows}", profile.patch()));
        profile
    }
    fn path(&self) -> PathBuf {
        self.dir.path().join("profiles/default").join(PATCH)
    }
    fn patch(&self) -> String {
        fs::read_to_string(self.path()).unwrap()
    }
    fn write(&self, raw: &str) {
        fs::write(self.path(), raw).unwrap();
    }
    /// The user's own edit of one setting.
    fn set(&self, id: &str, key: &str, value: Option<&str>) {
        let (file, seq) = patch_file(&self.patch()).unwrap();
        let (_, row) = find_row(&seq, id).unwrap().unwrap();
        let config = row.get_mapping("config").unwrap();
        match value {
            Some(value) => config.set(key, value),
            None => {
                config.remove(key);
            }
        }
        self.write(&file.to_string());
    }
    /// The user switches a plugin of the patch off, or on again.
    fn switch(&self, id: &str, off: bool) {
        let row = format!("- id: {id}\n");
        let switched = format!("{row}  disabled: true\n");
        let raw = self.patch();
        let next = if off {
            raw.replacen(&row, &switched, 1)
        } else {
            raw.replacen(&switched, &row, 1)
        };
        assert_ne!(next, raw);
        self.write(&next);
    }
    fn save(&self, input: &Input) {
        for (path, change) in [
            (self.path(), &input.patch),
            (self.dir.path().join(".env"), &input.environment),
            (
                self.dir.path().join(".credentials.yaml"),
                &input.credentials,
            ),
        ] {
            fs::write(path, &change.after).unwrap();
        }
    }
    /// One pass of the gateway over the profile while it listens on `port`,
    /// with these tools taken by some provider.
    fn pass(&mut self, search: bool, fetch: bool, port: u16) -> (State, State) {
        let mut input = Input::read(self.dir.path(), "default").unwrap();
        let snapshot = prepare_shared(
            &mut input,
            Options {
                profile: "default".into(),
                protocol: Protocol::ChatCompletions,
                model: Some("fixture-model".into()),
                make_default: true,
            },
            "fixture-local",
            &crate::gateway::model::Settings {
                port,
                ..Default::default()
            },
            &[],
            Wanted { search, fetch },
            self.snapshot.as_ref(),
            self.snapshot.as_ref(),
            false,
        )
        .unwrap();
        self.save(&input);
        let raw = self.patch();
        let stands = (snapshot.web.search.state, snapshot.web.fetch.state);
        // What is recorded is what the file holds: a tool is there whole
        // exactly when it is recorded as the gateway's.
        assert_eq!(
            (
                sent(&raw, Tool::Search, port),
                sent(&raw, Tool::Fetch, port)
            ),
            (stands.0 == State::Managed, stands.1 == State::Managed),
            "{raw}"
        );
        // It is recorded as it is saved.
        let saved: Snapshot =
            serde_json::from_value(serde_json::to_value(&snapshot).unwrap()).unwrap();
        assert!(saved.web == snapshot.web);
        self.snapshot = Some(snapshot);
        stands
    }
    fn sync(&mut self, search: bool, fetch: bool) -> (State, State) {
        self.pass(search, fetch, PORT)
    }
    fn detach(&mut self) {
        let mut input = Input::read(self.dir.path(), "default").unwrap();
        restore(self.snapshot.as_ref().unwrap(), &mut input).unwrap();
        self.save(&input);
        self.snapshot = None;
    }
    /// The patch of a profile like this one that was attached and detached
    /// with no provider taking either tool.
    fn untouched(rows: &str, bundled: bool) -> String {
        let mut profile = if bundled {
            Self::new(rows)
        } else {
            Self::bare(rows)
        };
        profile.sync(false, false);
        profile.detach();
        profile.patch()
    }
}
use State::{Conflict, Idle, Managed, Unsupported};

/// The rows a user wrote, how the two tools then stand, and the settings
/// that are still the user's afterwards.
type Case<'a> = (&'a str, (State, State), &'a [(&'a str, &'a str, &'a str)]);

#[test]
fn each_tool_is_written_whole_and_taken_back_whole() {
    let mut profile = Profile::new("");
    assert_eq!(profile.sync(false, false), (Idle, Idle));
    let attached = profile.patch();
    assert!(!has_row(&attached, WEB) && !has_row(&attached, WEB_API));

    assert_eq!(profile.sync(true, false), (Managed, Idle));
    let searching = profile.patch();
    assert_eq!(
        setting(&searching, WEB_API, "searchBaseURL").as_deref(),
        Some(BASE)
    );
    assert_eq!(
        setting(&searching, WEB_API, "searchApiKeyEnv").as_deref(),
        Some(KEY)
    );
    assert_eq!(
        setting(&searching, WEB, "searchProvider").as_deref(),
        Some("deepseek-search-api")
    );
    // A config in the patch replaces the bundle's whole, so what the bundle
    // said of pages is said again.
    assert_eq!(
        setting(&searching, WEB, "fetchProvider").as_deref(),
        Some("http")
    );
    for key in ["fetchBaseURL", "fetchApiKeyEnv"] {
        assert_eq!(setting(&searching, WEB_API, key), None);
    }
    // Nothing is rewritten that already stands.
    assert_eq!(profile.sync(true, false), (Managed, Idle));
    assert_eq!(profile.patch(), searching);

    assert_eq!(profile.sync(true, true), (Managed, Managed));
    let both = profile.patch();
    assert_eq!(
        setting(&both, WEB_API, "fetchBaseURL").as_deref(),
        Some(BASE)
    );
    assert_eq!(
        setting(&both, WEB_API, "fetchApiKeyEnv").as_deref(),
        Some(KEY)
    );
    assert_eq!(
        setting(&both, WEB, "fetchProvider").as_deref(),
        Some("deepseek-fetch-api")
    );
    assert_eq!(profile.sync(true, true), (Managed, Managed));
    assert_eq!(profile.patch(), both);
    // The address follows the port the gateway listens on.
    assert_eq!(profile.pass(true, true, 43999), (Managed, Managed));
    for key in ["searchBaseURL", "fetchBaseURL"] {
        assert_eq!(
            setting(&profile.patch(), WEB_API, key).as_deref(),
            Some("http://127.0.0.1:43999/v1/tools")
        );
    }
    assert_eq!(profile.sync(true, true), (Managed, Managed));
    assert_eq!(profile.patch(), both);

    // With its taker gone a tool is taken back by itself, and the provider
    // picked for it is the one from before.
    assert_eq!(profile.sync(false, true), (Idle, Managed));
    let fetching = profile.patch();
    for (id, key) in Tool::Search.keys() {
        assert_eq!(setting(&fetching, id, key), None, "{key}");
    }
    assert_eq!(profile.sync(true, false), (Managed, Idle));
    assert_eq!(
        setting(&profile.patch(), WEB, "fetchProvider").as_deref(),
        Some("http")
    );
    // With both gone the rows that were added go too.
    assert_eq!(profile.sync(false, false), (Idle, Idle));
    assert_eq!(profile.patch(), attached);

    // Detaching takes back whatever is there.
    assert_eq!(profile.sync(true, true), (Managed, Managed));
    profile.detach();
    let detached = profile.patch();
    assert_eq!(detached, Profile::untouched("", true));
    assert!(!has_row(&detached, WEB) && !has_row(&detached, WEB_API));
    assert!(!detached.contains("/v1/tools") && !detached.contains(KEY));
}

#[test]
fn a_setting_of_the_users_own_leaves_the_whole_tool_alone() {
    let own = "https://own.example.invalid/v1/tools";
    let cases: [Case<'_>; 9] = [
        (
            "- id: web-deepseek-api\n  config:\n    searchBaseURL: https://own.example.invalid/v1/tools\n",
            (Conflict, Managed),
            &[(WEB_API, "searchBaseURL", own)],
        ),
        (
            "- id: web-deepseek-api\n  config:\n    searchApiKeyEnv: FIXTURE_OWN_KEY\n",
            (Conflict, Managed),
            &[(WEB_API, "searchApiKeyEnv", "FIXTURE_OWN_KEY")],
        ),
        (
            "- id: web-deepseek-api\n  config:\n    fetchBaseURL: https://own.example.invalid/v1/tools\n    fetchApiKeyEnv: FIXTURE_OWN_KEY\n",
            (Managed, Conflict),
            &[
                (WEB_API, "fetchBaseURL", own),
                (WEB_API, "fetchApiKeyEnv", "FIXTURE_OWN_KEY"),
            ],
        ),
        (
            "- id: web\n  config:\n    searchProvider: fixture-search\n",
            (Conflict, Managed),
            &[(WEB, "searchProvider", "fixture-search")],
        ),
        (
            "- id: web\n  config:\n    fetchProvider: fixture-fetch\n",
            (Managed, Conflict),
            &[(WEB, "fetchProvider", "fixture-fetch")],
        ),
        // The bundle's own choice, said again in the patch, is nobody's.
        (
            "- id: web\n  config:\n    fetchProvider: http\n",
            (Managed, Managed),
            &[(WEB, "fetchProvider", "http")],
        ),
        // A provider the user picked that is the one the gateway picks
        // stays picked when the gateway lets go.
        (
            "- id: web\n  config:\n    searchProvider: deepseek-search-api\n    fetchProvider: deepseek-fetch-api\n",
            (Managed, Managed),
            &[
                (WEB, "searchProvider", "deepseek-search-api"),
                (WEB, "fetchProvider", "deepseek-fetch-api"),
            ],
        ),
        // Neither tool can be sent anywhere by a plugin that is off, nor by
        // one whose config cannot be read as it is written.
        (
            "- id: web-deepseek-api\n  disabled: true\n",
            (Conflict, Conflict),
            &[],
        ),
        (
            "- id: web\n  config: !!js process.env.FIXTURE\n",
            (Conflict, Conflict),
            &[],
        ),
    ];
    for (rows, stands, kept) in cases {
        let mut profile = Profile::new(rows);
        assert_eq!(profile.sync(true, true), stands, "{rows}");
        let raw = profile.patch();
        for (id, key, value) in kept {
            if stands == (Managed, Managed) {
                continue;
            }
            assert_eq!(setting(&raw, id, key).as_deref(), Some(*value), "{rows}");
        }
        // No key of the gateway's is put beside an address of the user's.
        for (tool, state) in [(Tool::Search, stands.0), (Tool::Fetch, stands.1)] {
            if state == Managed {
                continue;
            }
            for ((id, key), value) in tool.keys().into_iter().zip(tool.values(PORT)) {
                if !rows.contains("!!js") {
                    assert_ne!(setting(&raw, id, key), Some(value), "{rows} {key}");
                }
            }
        }
        // A second pass changes nothing, and with no taker nothing either.
        assert_eq!(profile.sync(true, true), stands, "{rows}");
        assert_eq!(profile.patch(), raw, "{rows}");
        profile.detach();
        let detached = profile.patch();
        assert_eq!(detached, Profile::untouched(rows, true), "{rows}");
        for (id, key, value) in kept {
            assert_eq!(
                setting(&detached, id, key).as_deref(),
                Some(*value),
                "{rows}"
            );
        }
        assert!(!detached.contains(BASE), "{rows}");

        let mut profile = Profile::new(rows);
        assert_eq!(profile.sync(false, false), (Idle, Idle), "{rows}");
        profile.detach();
        assert_eq!(profile.patch(), detached, "{rows}");
    }
}

#[test]
fn a_layer_above_the_profile_leaves_both_tools_alone() {
    // A home patch or an old settings file that says anything of the two
    // plugins replaces what the profile says of them; one that says nothing
    // of them is no obstacle.
    for (file, raw, stands) in [
        (
            PATCH,
            "- id: web\n  config:\n    searchProvider: fixture-search\n",
            (Conflict, Conflict),
        ),
        (
            PATCH,
            "- id: web-deepseek-api\n  config:\n    fetchApiKeyEnv: FIXTURE_OWN_KEY\n",
            (Conflict, Conflict),
        ),
        (
            PATCH,
            "- id: unrelated\n  config:\n    kept: true\n",
            (Managed, Managed),
        ),
        (
            "settings.yaml",
            "web-deepseek-api:\n  searchBaseURL: https://own.example.invalid/v1/tools\n",
            (Conflict, Conflict),
        ),
        (
            "settings.yaml",
            "unrelated:\n  kept: true\n",
            (Managed, Managed),
        ),
    ] {
        let mut profile = Profile::new("");
        fs::write(profile.dir.path().join(file), raw).unwrap();
        assert_eq!(profile.sync(true, true), stands, "{raw}");
        let patch = profile.patch();
        assert_eq!(has_row(&patch, WEB), stands.0 == Managed, "{raw}");
        assert_eq!(has_row(&patch, WEB_API), stands.0 == Managed, "{raw}");
        assert_eq!(
            fs::read_to_string(profile.dir.path().join(file)).unwrap(),
            raw
        );
    }
}

#[test]
fn bundles_that_are_not_on_disk_are_taken_to_be_as_shipped() {
    // A desktop install keeps its bundles in its own archive. A config
    // written for the plugin that picks providers still says what DSH ships
    // for it, and goes again once it says no more than that.
    let mut profile = Profile::bare("");
    assert_eq!(profile.sync(true, false), (Managed, Idle));
    let raw = profile.patch();
    assert_eq!(setting(&raw, WEB, "fetchProvider").as_deref(), Some("http"));
    assert_eq!(profile.sync(true, true), (Managed, Managed));
    assert_eq!(profile.sync(false, false), (Idle, Idle));
    let patch = profile.patch();
    assert!(!has_row(&patch, WEB) && !has_row(&patch, WEB_API));
    assert_eq!(profile.sync(true, true), (Managed, Managed));
    profile.detach();
    assert_eq!(profile.patch(), Profile::untouched("", false));

    // A bundle that switches one of the plugins off rules both tools out.
    let mut profile = Profile::new("");
    let bundle = profile
        .dir
        .path()
        .join("profiles/default/node_modules/fixture-bundle")
        .join(PATCH);
    let raw = fs::read_to_string(&bundle).unwrap();
    fs::write(&bundle, format!("{raw}      disabled: true\n")).unwrap();
    assert_eq!(profile.sync(true, true), (Unsupported, Unsupported));
    let patch = profile.patch();
    assert!(!has_row(&patch, WEB) && !has_row(&patch, WEB_API));
    profile.detach();
    assert_eq!(profile.patch(), Profile::untouched("", true));
}

#[test]
fn what_the_user_changes_afterwards_is_the_users() {
    let own = "https://own.example.invalid/v1/tools";
    let mut profile = Profile::new("");
    assert_eq!(profile.sync(true, true), (Managed, Managed));
    let both = profile.patch();
    // The user points searches somewhere else: the gateway's key reference
    // must not stay beside that address, nor its pick of a provider.
    profile.set(WEB_API, "searchBaseURL", Some(own));
    assert_eq!(profile.sync(true, true), (Conflict, Managed));
    let raw = profile.patch();
    assert_eq!(
        setting(&raw, WEB_API, "searchBaseURL").as_deref(),
        Some(own)
    );
    assert_eq!(setting(&raw, WEB_API, "searchApiKeyEnv"), None);
    assert_eq!(setting(&raw, WEB, "searchProvider"), None);
    // The user lets go of it again: the tool is the gateway's once more.
    profile.set(WEB_API, "searchBaseURL", None);
    assert_eq!(profile.sync(true, true), (Managed, Managed));
    // A setting of the gateway's that was deleted is written again.
    profile.set(WEB_API, "fetchApiKeyEnv", None);
    profile.set(WEB, "searchProvider", None);
    assert_eq!(profile.sync(true, true), (Managed, Managed));
    for ((id, key), value) in Tool::Fetch
        .keys()
        .into_iter()
        .zip(Tool::Fetch.values(PORT))
        .chain(
            Tool::Search
                .keys()
                .into_iter()
                .zip(Tool::Search.values(PORT)),
        )
    {
        assert_eq!(setting(&profile.patch(), id, key), Some(value), "{key}");
    }
    assert_eq!(
        sequence(&profile.patch()).unwrap().values().count(),
        sequence(&both).unwrap().values().count()
    );
    // Detached with a setting changed meanwhile, the profile keeps that one
    // and loses the rest.
    profile.set(WEB, "fetchProvider", Some("fixture-fetch"));
    profile.set(WEB_API, "searchApiKeyEnv", Some("FIXTURE_OWN_KEY"));
    profile.detach();
    let detached = profile.patch();
    assert_eq!(
        setting(&detached, WEB, "fetchProvider").as_deref(),
        Some("fixture-fetch")
    );
    assert_eq!(
        setting(&detached, WEB_API, "searchApiKeyEnv").as_deref(),
        Some("FIXTURE_OWN_KEY")
    );
    for (id, key) in [
        (WEB_API, "searchBaseURL"),
        (WEB_API, "fetchBaseURL"),
        (WEB_API, "fetchApiKeyEnv"),
        (WEB, "searchProvider"),
    ] {
        assert_eq!(setting(&detached, id, key), None, "{key}");
    }
}

#[test]
fn a_plugin_switched_off_afterwards_still_has_the_gateways_settings_taken_back() {
    // Nothing is written to a plugin the user switched off, but what was
    // written there before is taken back as anywhere else: switched on again
    // it must not send either tool to a gateway that let go of them.
    for detach in [false, true] {
        let mut profile = Profile::new("");
        assert_eq!(profile.sync(true, true), (Managed, Managed));
        profile.switch(WEB_API, true);
        if detach {
            profile.detach();
        } else {
            assert_eq!(profile.sync(true, true), (Conflict, Conflict));
        }
        let raw = profile.patch();
        let (_, row) = find_row(&sequence(&raw).unwrap(), WEB_API)
            .unwrap()
            .unwrap();
        assert_eq!(row.get("disabled").and_then(|v| v.to_bool()), Some(true));
        profile.switch(WEB_API, false);
        let raw = profile.patch();
        assert!(!sent(&raw, Tool::Search, PORT), "{raw}");
        assert!(!sent(&raw, Tool::Fetch, PORT), "{raw}");
        for tool in Tool::ALL {
            for (id, key) in tool.keys() {
                assert_eq!(setting(&raw, id, key), None, "{detach} {key}");
            }
        }
        if !detach {
            // Switched on again while a provider takes both, it is sent them
            // once more, and nothing is left behind when the profile is let go.
            assert_eq!(profile.sync(true, true), (Managed, Managed));
            profile.detach();
            assert!(!profile.patch().contains(BASE));
        }
    }
}

#[test]
fn the_tools_a_request_would_find_a_taker_for_are_the_ones_wanted() {
    use crate::gateway::model::Edit;
    let mut store = Store::default();
    for name in ["first", "second"] {
        store
            .edit(
                Edit::SaveDshProvider {
                    buffer_complete_response: None,
                    take_web_search: Some(name == "second"),
                    take_web_fetch: Some(name == "second"),
                    endless_mode: None,
                    upstream_retry_seconds: None,
                    normal_retry_seconds: None,
                    risk_codes: None,
                    retry_intensity: None,
                    limit_retry_seconds: None,
                    limit_rest_seconds: None,
                    quota_access_token: None,
                    id: None,
                    name: Some(name.into()),
                    base_url: format!("https://{name}.example.invalid/v1"),
                    token: "fixture".into(),
                    protocol: Protocol::ChatCompletions,
                    abilities: None,
                    kind: None,
                    quota_off: None,
                    special_only: None,
                },
                false,
            )
            .unwrap();
    }
    let both = Wanted {
        search: true,
        fetch: true,
    };
    let (first, second) = (store.providers[0].id.clone(), store.providers[1].id.clone());
    store.mode = "auto".into();
    for provider in &mut store.providers {
        provider.queued = false;
    }
    // A provider outside the queue takes nothing.
    assert_eq!(wanted(&store), Wanted::default());
    store.providers[1].queued = true;
    assert_eq!(wanted(&store), both);
    // In manual mode the queue says nothing, and the one chosen everything.
    store.mode = "manual".into();
    store.selected = Some(first);
    assert_eq!(wanted(&store), Wanted::default());
    store.selected = Some(second.clone());
    assert_eq!(wanted(&store), both);
    store.delegates.get_mut(&second).unwrap().web_search = false;
    assert_eq!(
        wanted(&store),
        Wanted {
            search: false,
            fetch: true
        }
    );
    // With no profile attached there is nothing to bring up to date.
    assert!(!stale(&store, Path::new("/fixture-missing")));
    assert!(view(store.dsh.as_ref()).is_none());
}
