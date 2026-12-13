//! What the gateway writes into a profile must be YAML that DSH's strict
//! parser reads, whatever layout the profile had: yaml-edit reads and writes
//! layouts that DSH rejects.
use super::tests::prepare;
use super::*;
use std::fs;

const PORT: u16 = 43721;
const NAMED: &str = "- id: llm-pi-ai\n  name: \"@deepseek-ai/dsh-llm-pi-ai\"\n";

/// A home whose profile patch is `patch`. Its bundles cannot be read, as in
/// a desktop install, so a config the gateway makes starts empty.
fn home(patch: &str) -> tempfile::TempDir {
    let dir = super::tests::fixture();
    let profile = dir.path().join("profiles/default");
    fs::write(
        profile.join("package.json"),
        r#"{"dsh":{"profile":{"bundles":[]}}}"#,
    )
    .unwrap();
    fs::write(profile.join(PATCH), patch).unwrap();
    dir
}
fn options(make_default: bool) -> Options {
    Options {
        profile: "default".into(),
        protocol: Protocol::ChatCompletions,
        model: Some("fixture-model".into()),
        make_default,
    }
}
fn attach(dir: &Path, make_default: bool, previous: Option<&Snapshot>) -> (Input, Snapshot) {
    let mut input = Input::read(dir, "default").unwrap();
    let snapshot = prepare(
        &mut input,
        options(make_default),
        "fixture-local",
        PORT,
        &[],
        previous,
    );
    let snapshot = snapshot.unwrap_or_else(|e| {
        panic!(
            "{}:\n{}",
            e.message,
            input.patch.before.as_deref().unwrap_or_default()
        )
    });
    assert_written(&input);
    (input, snapshot)
}
fn stop(dir: &Path, snapshot: &Snapshot) -> Input {
    let mut input = Input::read(dir, "default").unwrap();
    if let Err(e) = restore(snapshot, &mut input) {
        panic!(
            "{}:\n{}",
            e.message,
            input.patch.before.as_deref().unwrap_or_default()
        );
    }
    assert_written(&input);
    input
}
fn save(dir: &Path, input: &Input) {
    fs::write(input.dir.join(PATCH), &input.patch.after).unwrap();
    fs::write(dir.join(".env"), &input.environment.after).unwrap();
    fs::write(dir.join(".credentials.yaml"), &input.credentials.after).unwrap();
    if let Some(change) = &input.home_patch {
        fs::write(dir.join(PATCH), &change.after).unwrap();
    }
    if let Some(change) = &input.settings {
        fs::write(dir.join("settings.yaml"), &change.after).unwrap();
    }
}
fn assert_written(input: &Input) {
    let changes = [&input.patch, &input.credentials]
        .into_iter()
        .chain(&input.home_patch)
        .chain(&input.settings);
    for change in changes {
        assert!(strict(&change.after), "not strict YAML:\n{}", change.after);
    }
}
/// The route as the gateway writes it: a JSON object after its key.
fn route(raw: &str) -> String {
    let start = raw.find("vela: {\"").unwrap() + "vela: ".len();
    let mut values =
        serde_json::Deserializer::from_str(&raw[start..]).into_iter::<serde_json::Value>();
    values.next().unwrap().unwrap();
    raw[start..start + values.byte_offset()].to_owned()
}
/// The patch with its providers as DSH lays a flow mapping out when it saves
/// the file again: npm `yaml` keeps it flow and spreads it over lines once it
/// is too long for one.
fn dsh_saved(raw: &str, other: &str) -> String {
    let route = route(raw);
    let json: serde_json::Value = serde_json::from_str(&route).unwrap();
    let pretty = serde_json::to_string_pretty(&json)
        .unwrap()
        .replace('\n', "\n          ");
    let block = format!("    providers:\n      vela: {route}\n");
    assert!(raw.contains(&block), "{raw}");
    raw.replace(
        &block,
        &format!("    providers:\n      {{\n{other}        vela:\n          {pretty}\n      }}\n"),
    )
}

#[test]
fn strict_parser_rejects_what_v0_59_wrote_and_reads_the_manual_fix() {
    let route = r#"{"api":"openai-completions","apiKeyEnv":"VELA_GATEWAY_KEY","models":[{"id":"m"}],"retryPolicy":{"maxRetries":0,"mode":"normal"}}"#;
    let written = format!("{NAMED}  config:\n    providers:\n      {{\nvela: {route}}}\n");
    assert!(!strict(&written));
    assert!(!strict(&format!(
        "{NAMED}  config:\n    providers:\n      {{\n}}\n"
    )));
    assert!(strict(&format!(
        "{NAMED}  config:\n    providers:\n      vela: {route}\n"
    )));
    // yaml-edit reads it all the same, which is why the gateway took it.
    assert!(sequence(&written).is_ok());
}

#[test]
fn attach_without_providers_writes_them_as_a_block() {
    for patch in [
        "[]\n".to_owned(),
        "- id: unrelated\n  config:\n    x: 1\n".to_owned(),
        NAMED.to_owned(),
        format!("{NAMED}  config:\n    extra: keep\n"),
        format!("{NAMED}  config:\n    providers: {{}}\n"),
    ] {
        let dir = home(&patch);
        let (input, _) = attach(dir.path(), true, None);
        let after = &input.patch.after;
        assert!(after.contains("    providers:\n      vela: {\""), "{after}");
        assert!(after.contains("- id: agent-default-model\n"), "{after}");
    }
}

/// A profile whose providers DSH saved as a flow mapping over several lines.
/// v0.59.0 put the route in a flow mapping where an earlier stop had left
/// `providers: {}`; DSH spread it over lines when it saved the profile; a
/// stop then left `{` and `}` on lines of their own with `}` at the first
/// column, and the next attach wrote the route at the first column too.
#[test]
fn stop_and_attach_after_dsh_spread_the_providers_over_lines() {
    for (patch, other) in [
        ("[]\n".to_owned(), ""),
        (format!("{NAMED}  config:\n    extra: keep\n"), ""),
        (
            format!("{NAMED}  config:\n    extra: keep\n"),
            "        other: !!js process.env.PROVIDER,\n",
        ),
    ] {
        for make_default in [false, true] {
            let dir = home(&patch);
            let (input, snapshot) = attach(dir.path(), make_default, None);
            save(dir.path(), &input);
            let spread = dsh_saved(&input.patch.after, other);
            fs::write(input.dir.join(PATCH), &spread).unwrap();
            // A mapping save or a second attach writes the route again.
            let (input, _) = attach(dir.path(), make_default, Some(&snapshot));
            assert!(
                input.patch.after.contains("\n      vela: {\""),
                "{}",
                input.patch.after
            );
            // A stop takes it out.
            let input = stop(dir.path(), &snapshot);
            let rows = sequence(&input.patch.after).unwrap();
            assert!(owned_route(&rows).unwrap().is_none());
            if !other.is_empty() {
                assert!(
                    input
                        .patch
                        .after
                        .contains("other: !!js process.env.PROVIDER"),
                    "{}",
                    input.patch.after
                );
            }
            save(dir.path(), &input);
            // The next attach puts it back.
            let (input, _) = attach(dir.path(), make_default, None);
            assert!(
                input.patch.after.contains("\n      vela: {\""),
                "{}",
                input.patch.after
            );
        }
    }
}

/// A profile v0.59.0 already wrote unreadable for DSH is set right by the
/// next attach, mapping save or stop.
#[test]
fn providers_written_at_the_first_column_are_laid_out_again() {
    let dir = home(&format!("{NAMED}  config:\n    extra: keep\n"));
    let (input, snapshot) = attach(dir.path(), false, None);
    save(dir.path(), &input);
    let route = route(&input.patch.after);
    let block = format!("    providers:\n      vela: {route}\n");
    let written = input.patch.after.replace(
        &block,
        &format!("    providers:\n      {{\nvela: {route}}}\n"),
    );
    assert!(!strict(&written));
    fs::write(input.dir.join(PATCH), &written).unwrap();

    let (input, again) = attach(dir.path(), false, Some(&snapshot));
    assert!(input.patch.after.contains(&block), "{}", input.patch.after);
    let input = stop(dir.path(), &again);
    assert!(input.patch.after.contains("extra: keep"));

    fs::write(input.dir.join(PATCH), &written).unwrap();
    let input = stop(dir.path(), &snapshot);
    assert!(owned_route(&sequence(&input.patch.after).unwrap())
        .unwrap()
        .is_none());
}

#[test]
fn providers_already_written_keep_their_layout() {
    let dir = home(&format!(
        "{NAMED}  config:\n    providers: {{other: {{api: x}}}} # keep\n"
    ));
    let (input, _) = attach(dir.path(), false, None);
    assert_eq!(
        input.patch.after,
        format!(
            "{NAMED}  config:\n    providers: {{other: {{api: x}}, vela: {}}} # keep\n",
            route(&input.patch.after)
        )
    );
    let block = format!("{NAMED}  config:\n    providers:\n      other: {{api: x}} # keep\n");
    let dir = home(&block);
    let (input, _) = attach(dir.path(), false, None);
    assert_eq!(
        input.patch.after,
        format!("{block}      vela: {}\n", route(&input.patch.after))
    );
}

#[test]
fn flow_configs_in_home_overrides_stay_readable() {
    for (settings, home_patch) in [
        (
            "llm-pi-ai: {}\nagent-default-model: {}\n",
            "- id: llm-pi-ai\n  config: {extra: home}\n",
        ),
        (
            "llm-pi-ai:\n  {\n    extra: settings\n  }\nagent-default-model: {provider: x}\n",
            "- id: llm-pi-ai\n  config:\n    {\n      extra: home\n    }\n",
        ),
    ] {
        let dir = home("[]\n");
        fs::write(dir.path().join("settings.yaml"), settings).unwrap();
        fs::write(dir.path().join(PATCH), home_patch).unwrap();
        let (input, snapshot) = attach(dir.path(), true, None);
        for change in [&input.home_patch, &input.settings] {
            let after = &change.as_ref().unwrap().after;
            assert!(after.contains(&route(after)), "{after}");
        }
        save(dir.path(), &input);
        let input = stop(dir.path(), &snapshot);
        for change in [&input.home_patch, &input.settings] {
            let after = &change.as_ref().unwrap().after;
            assert!(!after.contains("vela"), "{after}");
        }
    }
}

#[test]
fn rows_added_to_an_indented_patch_take_its_column() {
    let patch = "# keep\n  - id: unrelated\n    config:\n      x: 1\n";
    let dir = home(patch);
    let (input, snapshot) = attach(dir.path(), true, None);
    assert!(
        input.patch.after.starts_with("# keep\n  - id: llm-pi-ai\n"),
        "{}",
        input.patch.after
    );
    assert!(input.patch.after.contains("\n  - id: unrelated\n"));
    save(dir.path(), &input);
    let input = stop(dir.path(), &snapshot);
    assert_eq!(input.patch.after, patch);
}

#[test]
fn every_layout_attaches_and_stops_in_strict_yaml() {
    for patch in [
        format!("{NAMED}  config: {{}}\n"),
        format!("{NAMED}  config: {{extra: keep}}\n"),
        format!("{NAMED}  config:\n    {{}}\n"),
        format!("{NAMED}  config:\n    {{\n      extra: keep\n    }}\n"),
        format!("{NAMED}  config:\n    providers:\n      {{}}\n"),
        format!("{NAMED}  config:\n    providers:\n      {{\n      }}\n"),
        format!("{NAMED}  config: # keep\n    extra: keep\n"),
        format!("{NAMED}  config:\n    extra: keep").replace('\n', "\r\n"),
        "-   id: llm-pi-ai\n    config:\n        extra: keep\n".into(),
        "- {id: llm-pi-ai, name: x}\n".into(),
        format!("---\n{NAMED}  config:\n    extra: keep\n# end\n"),
        format!("{NAMED}- id: agent-default-model\n  config: {{}}\n"),
        format!("{NAMED}- id: agent-default-model\n  config:\n    {{\n      model: x\n    }}\n"),
    ] {
        for make_default in [false, true] {
            let dir = home(&patch);
            let (input, snapshot) = attach(dir.path(), make_default, None);
            save(dir.path(), &input);
            stop(dir.path(), &snapshot);
        }
    }
}

/// v0.59.0 wrote `refs: {...}` into credentials it made; DSH spreads it over
/// lines once the key no longer fits on one.
#[test]
fn references_spread_over_lines_are_taken_out_in_strict_yaml() {
    let dir = home("[]\n");
    fs::remove_file(dir.path().join(".credentials.yaml")).unwrap();
    let (input, snapshot) = attach(dir.path(), false, None);
    assert_eq!(
        input.credentials.after,
        "version: 1\nrefs:\n  VELA_GATEWAY_KEY: fixture-local\n"
    );
    save(dir.path(), &input);
    fs::write(
        dir.path().join(".credentials.yaml"),
        "version: 1\nrefs:\n  {\n    VELA_GATEWAY_KEY: fixture-local\n  }\n",
    )
    .unwrap();
    attach(dir.path(), false, Some(&snapshot));
    let input = stop(dir.path(), &snapshot);
    assert_eq!(input.credentials.after, "version: 1\nrefs: {}\n");
}

/// Only a mapping the gateway changes is laid out again: the others keep
/// their bytes, and comments between entries stay with the entries.
#[test]
fn only_mappings_the_gateway_changes_are_laid_out_again() {
    const UNTOUCHED: &str = "- id: web\n  config: {\n    # fetch\n    enabled: true, # on\n    timeout: 30\n  }\n- id: agent-default-model\n  config: {\n    provider: relay, # mine\n    model: fixture-model\n  }\n";
    const DEFAULT_SETTINGS: &str =
        "agent-default-model: {\n    provider: relay, # mine\n    model: fixture-model\n  }\n";
    let patch = format!(
        "{UNTOUCHED}{NAMED}  config:\n    providers: {{ # relays\n      # main\n      relay: {{baseURL: 'https://relay.example.invalid/v1'}}, # first\n      # backup\n      other: {{\n        baseURL: 'https://other.example.invalid/v1'\n      }}, # second\n    }}\n- id: unrelated\n  config: {{keep: true}}\n"
    );
    let settings =
        format!("{DEFAULT_SETTINGS}llm-pi-ai: {{\n    # home\n    extra: settings\n  }}\n");
    assert!(strict(&patch) && strict(&settings));
    let dir = home(&patch);
    fs::write(dir.path().join("settings.yaml"), &settings).unwrap();
    let comments = ["# relays", "# main", "# first", "# backup", "# second"];
    let (input, snapshot) = attach(dir.path(), false, None);
    let after = &input.patch.after;
    assert!(after.starts_with(UNTOUCHED), "{after}");
    assert!(comments.iter().all(|c| after.contains(c)), "{after}");
    assert!(
        after.contains(&format!("\n      vela: {}\n", route(after))),
        "{after}"
    );
    assert!(
        after.ends_with("\n- id: unrelated\n  config: {keep: true}\n"),
        "{after}"
    );
    let after = &input.settings.as_ref().unwrap().after;
    assert!(after.starts_with(DEFAULT_SETTINGS), "{after}");
    assert!(
        after.contains("\n  # home\n  extra: settings\n") && after.contains(&route(after)),
        "{after}"
    );
    save(dir.path(), &input);

    let input = stop(dir.path(), &snapshot);
    let after = &input.patch.after;
    assert!(after.starts_with(UNTOUCHED), "{after}");
    assert!(comments.iter().all(|c| after.contains(c)), "{after}");
    assert!(!after.contains("vela"), "{after}");
    let after = &input.settings.as_ref().unwrap().after;
    assert!(
        after.starts_with(DEFAULT_SETTINGS) && !after.contains("vela"),
        "{after}"
    );
}
