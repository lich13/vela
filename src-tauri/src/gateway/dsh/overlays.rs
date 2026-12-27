//! Only existing home overrides participate in the shared profile transaction.
use super::*;

fn configs(raw: &str, settings: bool) -> Result<(YamlFile, BTreeMap<String, Mapping>)> {
    let raw = &unfold(raw);
    let file = YamlFile::from_str(raw).map_err(|_| error("DSH 全局覆盖 YAML 无效"))?;
    let doc = yaml(raw)?;
    let mut configs = BTreeMap::new();
    if settings {
        let root = file
            .document()
            .and_then(|d| d.as_mapping())
            .ok_or_else(|| error("DSH settings 必须是映射"))?;
        for id in [PI, DEFAULT] {
            if root.contains_key(id) {
                root.get_mapping(id)
                    .ok_or_else(|| error("DSH settings 覆盖无法静态解析"))?;
                configs.insert(id.into(), mapping(&root, id)?);
            }
        }
    } else {
        let seq = file
            .document()
            .and_then(|d| d.as_sequence())
            .ok_or_else(|| error("DSH home patch 必须是数组"))?;
        for id in [PI, DEFAULT] {
            if let Some((_, row)) = find_row(&seq, id)? {
                if row
                    .get("disabled")
                    .is_some_and(|v| v.to_bool() != Some(false))
                {
                    return Err(error("DSH home 覆盖禁用了模型插件，请先处理"));
                }
                if row.contains_key("config") {
                    row.get_mapping("config")
                        .ok_or_else(|| error("DSH home 配置无法静态解析"))?;
                    configs.insert(id.into(), mapping(&row, "config")?);
                }
            }
        }
    }
    drop(doc);
    Ok((file, configs))
}

/// The default a file above the profiles names, which every profile starts
/// its sessions with whatever its own patch says: `settings.yaml`'s where it
/// names one, and otherwise the home patch's. With the provider it names now
/// comes the one the same file named before the gateway wrote to it, as
/// `snapshot` kept it. `None` where neither file names a default.
pub(super) fn default_above(
    home: &Path,
    snapshot: Option<&Snapshot>,
) -> Result<Option<(Option<String>, Option<String>)>> {
    for (file, settings) in [("settings.yaml", true), (PATCH, false)] {
        let provider = |raw: &str| -> Result<Option<Option<String>>> {
            let (_, configs) = configs(raw, settings)?;
            let default = configs.get(DEFAULT);
            Ok(default.map(|config| string(config.get("provider"))))
        };
        let Some(raw) = text(&home.join(file))? else {
            continue;
        };
        let Some(named) = provider(&raw)? else {
            continue;
        };
        let kept = snapshot.and_then(|kept| {
            if settings {
                kept.settings.as_ref()
            } else {
                kept.home_patch.as_ref()
            }
        });
        let before = match kept.and_then(|change| change.before.as_deref()) {
            Some(raw) => provider(raw)?.flatten(),
            None => None,
        };
        return Ok(Some((named, before)));
    }
    Ok(None)
}

/// Writes the route, and for a profile made the default the default, into
/// the files above the profiles that name them. With `keep_above` the
/// default there is left as it stands: the user pointed it elsewhere, and
/// the profile is made the default in its own patch alone.
pub(super) fn prepare(
    input: &mut Input,
    options: &Options,
    route: &Mapping,
    previous: Option<&Snapshot>,
    keep_above: bool,
) -> Result<()> {
    if let Some(previous) = previous.filter(|p| p.active) {
        check(previous, input)?;
    }
    for (change, settings) in [(&mut input.home_patch, false), (&mut input.settings, true)] {
        let Some(change) = change else { continue };
        let (file, configs) = configs(change.before.as_deref().unwrap_or_default(), settings)?;
        if let Some(pi) = configs.get(PI) {
            let providers = mapping(pi, "providers")?;
            if providers.contains_key(ROUTE) && previous.is_none_or(|p| !p.active) {
                return Err(error("DSH 全局覆盖已有同名路由，请先处理"));
            }
            providers.set(ROUTE, route.clone());
        }
        let set = options.make_default && !keep_above;
        if let Some(default) = configs.get(DEFAULT).filter(|_| set) {
            default.set("provider", ROUTE);
            if previous.is_none_or(|p| !p.active) || options.model.is_some() {
                default.set(
                    "model",
                    options
                        .model
                        .as_deref()
                        .ok_or_else(|| error("请选择默认模型"))?,
                );
            }
        }
        change.after = refold(
            change.before.as_deref().unwrap_or_default(),
            file.to_string(),
        );
    }
    Ok(())
}

fn reconcile(raw: &str, snapshot: &Change, settings: bool, restore: bool) -> Result<String> {
    let (file, current) = configs(raw, settings)?;
    let (_, applied) = configs(&snapshot.after, settings)?;
    let (_, original) = configs(snapshot.before.as_deref().unwrap_or_default(), settings)?;
    for id in [PI, DEFAULT] {
        let (Some(after), Some(current)) = (applied.get(id), current.get(id)) else {
            // A default named here since, or taken out, is the user's choice
            // of where sessions start, like one they change.
            if id == PI && (applied.contains_key(id) || current.contains_key(id)) {
                return Err(conflict());
            }
            continue;
        };
        let before = original.get(id);
        if id == PI {
            let route = |map: &Mapping| map.get_mapping("providers").and_then(|m| m.get(ROUTE));
            check_route(route(current), route(after))?;
            if restore {
                restore_field(
                    &mapping(current, "providers")?,
                    ROUTE,
                    before.and_then(route),
                );
            }
        } else {
            // The default is the gateway's only while it names the gateway's
            // route. One the user has pointed elsewhere is theirs, model and
            // all: the profiles under it have left by their choice.
            let routed =
                |config: &Mapping| string(config.get("provider")).as_deref() == Some(ROUTE);
            if !routed(after) || !routed(current) {
                continue;
            }
            for key in ["provider", "model"] {
                if !equal(before.and_then(|c| c.get(key)), after.get(key)) {
                    if !equal(current.get(key), after.get(key)) {
                        continue;
                    }
                    if restore {
                        restore_field(current, key, before.and_then(|c| c.get(key)));
                    }
                }
            }
        }
    }
    Ok(refold(raw, file.to_string()))
}

pub(super) fn check(snapshot: &Snapshot, input: &Input) -> Result<()> {
    for (before, current, settings) in [
        (&snapshot.home_patch, &input.home_patch, false),
        (&snapshot.settings, &input.settings, true),
    ] {
        if let Some(before) = before {
            // A file taken away says nothing any more, like one emptied: a
            // default it named is the user's to take out with it. Only the
            // route written into it is missed.
            let empty = if settings { "{}" } else { "[]" };
            let current = current.as_ref().and_then(|c| c.before.as_deref());
            reconcile(current.unwrap_or(empty), before, settings, false)?;
        } else if let Some(current) = current {
            if configs(&current.after, settings)?.1.contains_key(PI) {
                return Err(conflict());
            }
        }
    }
    Ok(())
}

pub(super) fn restore(snapshot: &Snapshot, input: &mut Input) -> Result<()> {
    for (snapshot, current, settings) in [
        (&snapshot.home_patch, &mut input.home_patch, false),
        (&snapshot.settings, &mut input.settings, true),
    ] {
        if let (Some(snapshot), Some(current)) = (snapshot, current) {
            current.after = reconcile(
                current.before.as_deref().unwrap_or_default(),
                snapshot,
                settings,
                true,
            )?;
        }
    }
    Ok(())
}

/// The files above the profiles as `restore` leaves them, each where what the
/// gateway wrote into it still stands.
pub(super) fn restored(home: &Path, snapshot: &Snapshot) -> Result<Vec<(PathBuf, Change)>> {
    let mut files = vec![];
    for (file, written, settings) in [
        (PATCH, &snapshot.home_patch, false),
        ("settings.yaml", &snapshot.settings, true),
    ] {
        let path = home.join(file);
        let (Some(written), Some(raw)) = (written, text(&path)?) else {
            continue;
        };
        match reconcile(&raw, written, settings, true) {
            Ok(after) => files.push((
                path,
                Change {
                    before: Some(raw),
                    after,
                },
            )),
            Err(error) if error.code == code::CONFLICT => {}
            Err(error) => return Err(error),
        }
    }
    Ok(files)
}
