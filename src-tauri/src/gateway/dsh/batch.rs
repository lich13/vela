use super::*;

type ProfileInput = (PathBuf, Option<String>, Vec<(PathBuf, String)>);
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileResult {
    pub profile: String,
    pub status: &'static str,
    pub error: Option<String>,
}

#[derive(Serialize)]
pub struct Batch {
    pub state: View,
    pub results: Vec<ProfileResult>,
}
impl Gateway {
    pub(in crate::gateway) async fn restart_dsh(
        &self,
        home: &Path,
        expected: &str,
    ) -> Result<View> {
        let _listener = self.0.registry.lifecycle.lock().await;
        let _lifecycle = self.0.lifecycle.lock().await;
        let mut revision = expected.to_owned();
        let snapshot = {
            let mut s = self.0.inner.lock();
            // Asked for of a state since changed, nothing is done: settling
            // the profiles below already writes to those that left.
            if self.view_revision(&s) != expected {
                return Err(conflict());
            }
            let mut next = s.store.clone();
            if let Some(saved) = settle_gone(&self.0.data, home, &mut next, &s.revision)? {
                s.revision = saved;
                self.replace_store(&mut s, next.clone());
                revision = self.view_revision(&s);
            }
            let detached = settle_detached(home, &mut next)?;
            // A profile that left by the user's choice, or was pointed
            // elsewhere in DSH while it was not attached, comes back
            // attached as it stands: its default is not set again.
            if settle_choices(home, &mut next) || detached {
                s.revision = next.persist(&self.0.data.join("gateway.json"), &s.revision)?;
                self.replace_store(&mut s, next);
                revision = self.view_revision(&s);
            }
            s.store
                .dsh
                .clone()
                .ok_or_else(|| error("请先在 DSH 接入面板选择 profile"))?
        };
        let profiles = snapshot.entries();
        for profile in profiles.values().filter(|p| p.active) {
            let input = Input::read(home, &profile.options.profile)?;
            let owned = snapshot
                .for_profile(&profile.options.profile)
                .ok_or_else(|| AppError::new(code::CONFLICT, "DSH 接入配置已变更，请重试"))?;
            check_owned(&owned, &input)?;
        }
        let first = |index| match index {
            0 => Import::Found,
            _ => Import::Nothing,
        };
        for (index, profile) in profiles.values().enumerate() {
            let mut options = profile.options.clone();
            if profile.active {
                options.model = None;
            }
            revision = self
                .attach_dsh_locked(home, options, &revision, None, first(index), false)
                .await?
                .revision;
        }
        self.try_view()
    }
    /// Attaches `options.profile`, and with `all` every other profile, as
    /// `options` says. With `keep_chosen` a profile whose default is the
    /// user's own as its files stand is attached without it: the route is
    /// brought up to date and the default left where they pointed it. A
    /// default they pointed elsewhere in a file above the profiles is all
    /// the profiles': one attached beside those kept is made the default in
    /// its own patch alone. With `official_key` DSH's own key of DeepSeek's is
    /// added as a provider that follows it, in the change that attaches the
    /// first profile; a profile kept as the user left it asks for none.
    #[allow(clippy::too_many_arguments)]
    pub async fn attach_dsh_profiles(
        &self,
        home: &Path,
        options: Options,
        all: bool,
        expected: &str,
        preview: Option<&str>,
        keep_chosen: bool,
        official_key: bool,
    ) -> Result<Batch> {
        let _listener = self.0.registry.lifecycle.lock().await;
        let _lifecycle = self.0.lifecycle.lock().await;
        if self.try_view()?.revision != expected {
            return Err(conflict());
        }
        let mut profiles = vec![options.profile.clone()];
        if all {
            profiles.extend(
                selection::profiles(home)?
                    .into_iter()
                    .filter(|p| p != &options.profile),
            );
        }
        // Validate every existing profile before changing the first participant.
        let port = self.0.registry.listener.view().port;
        let mut store = self.0.inner.lock().store.clone();
        let import = if official_key && !keep_chosen {
            Import::FoundAndKey
        } else {
            Import::Found
        };
        self.take_in(home, &options, &mut store, port, import)?;
        store.settings.port = port;
        let models = models::for_store(&store);
        let own: Vec<String> = store
            .dsh
            .as_ref()
            .filter(|_| keep_chosen)
            .map(|shared| {
                let profiles = shared.entries().into_values();
                let own = profiles.filter(|profile| left(home, shared, profile));
                own.map(|profile| profile.options.profile).collect()
            })
            .unwrap_or_default();
        // Where the profiles kept start their sessions is named above them
        // wherever a file there names a default: it is not pointed back at
        // the route for a profile attached beside them.
        let keep_above = !own.is_empty()
            && overlays::default_above(home, None)?
                .is_some_and(|(named, _)| named.as_deref() != Some(ROUTE));
        let profiles: Vec<Options> = profiles
            .into_iter()
            .map(|profile| Options {
                make_default: options.make_default && !own.contains(&profile),
                profile,
                ..options.clone()
            })
            .collect();
        let mut inputs = Vec::new();
        for (index, target) in profiles.iter().enumerate() {
            let profile = &target.profile;
            let mut input = Input::read(home, profile)?;
            if index == 0 && preview.is_some_and(|v| v != input.revision()) {
                return Err(conflict());
            }
            for path in [
                input.dir.join(PATCH),
                home.join(".env"),
                home.join(".credentials.yaml"),
                home.join(PATCH),
                home.join("settings.yaml"),
            ] {
                editor::no_symlinks(home, &path)?;
                if std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) {
                    return Err(error("DSH 目标文件只读，尚未修改任何 profile"));
                }
            }
            let previous = store.dsh.as_ref().and_then(|s| s.for_profile(profile));
            prepare_shared(
                &mut input,
                target.clone(),
                &store.local_token,
                &store.settings,
                &models,
                web::wanted(&store),
                previous.as_ref(),
                store.dsh.as_ref(),
                keep_above,
            )?;
            inputs.push((input.dir.join(PATCH), input.patch.before, input.layers));
        }
        self.apply_dsh_profiles(
            home, expected, preview, profiles, inputs, import, keep_above,
        )
        .await
    }
    /// Attaches each of `profiles` as its own options say, `import` with the
    /// first, with `keep_above` as `attach_dsh_locked` has it.
    #[allow(clippy::too_many_arguments)]
    async fn apply_dsh_profiles(
        &self,
        home: &Path,
        expected: &str,
        preview: Option<&str>,
        profiles: Vec<Options>,
        inputs: Vec<ProfileInput>,
        import: Import,
        keep_above: bool,
    ) -> Result<Batch> {
        let mut results = vec![];
        let mut failed = false;
        let mut revision = expected.to_owned();
        for (index, current) in profiles.into_iter().enumerate() {
            let profile = current.profile.clone();
            if failed {
                results.push(ProfileResult {
                    profile,
                    status: "pending",
                    error: None,
                });
                continue;
            }
            let unchanged = || -> Result<()> {
                let input = &inputs[index];
                if text(&input.0)? != input.1 {
                    return Err(conflict());
                }
                for (path, raw) in &input.2 {
                    if path != &home.join(PATCH)
                        && path != &home.join("settings.yaml")
                        && text(path)?.as_deref() != Some(raw)
                    {
                        return Err(conflict());
                    }
                }
                Ok(())
            };
            let result = match unchanged() {
                Err(error) => Err(error),
                Ok(()) => {
                    self.attach_dsh_locked(
                        home,
                        current,
                        &revision,
                        if index == 0 { preview } else { None },
                        if index == 0 { import } else { Import::Nothing },
                        keep_above,
                    )
                    .await
                }
            };
            match result {
                Ok(state) => {
                    revision = state.revision;
                    results.push(ProfileResult {
                        profile,
                        status: "success",
                        error: None,
                    });
                }
                Err(error) => {
                    if let Some(record) =
                        crate::events::Record::configuration_failure(ClientId::Dsh, &error, false)
                    {
                        if let Some(events) = self.0.diagnostics.lock().as_ref() {
                            events.emit(record);
                        }
                    }
                    failed = true;
                    results.push(ProfileResult {
                        profile,
                        status: "failed",
                        error: Some(error.message),
                    });
                }
            }
        }
        Ok(Batch {
            state: self.try_view()?,
            results,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn a_conflict_after_preflight_keeps_success_and_marks_remaining_profiles() {
        let (home, _parent, gateway) = super::super::shared_profile_tests::fixture();
        let profiles: Vec<Options> = ["desktop", "headless", "web"]
            .into_iter()
            .map(|profile| Options {
                profile: profile.into(),
                ..super::super::shared_profile_tests::options()
            })
            .collect();
        let inputs = profiles
            .iter()
            .map(|p| {
                let input = Input::read(home.path(), &p.profile).unwrap();
                (input.dir.join(PATCH), input.patch.before, input.layers)
            })
            .collect();
        std::fs::write(
            home.path().join("profiles/headless").join(PATCH),
            "# external edit\n[]\n",
        )
        .unwrap();
        let result = gateway
            .apply_dsh_profiles(
                home.path(),
                &gateway.try_view().unwrap().revision,
                None,
                profiles,
                inputs,
                Import::Found,
                false,
            )
            .await
            .unwrap();
        assert_eq!(
            result.results.iter().map(|r| r.status).collect::<Vec<_>>(),
            ["success", "failed", "pending"]
        );
        assert!(
            std::fs::read_to_string(home.path().join("profiles/desktop").join(PATCH))
                .unwrap()
                .contains(ROUTE)
        );
        assert!(
            !std::fs::read_to_string(home.path().join("profiles/web").join(PATCH))
                .unwrap()
                .contains(ROUTE)
        );
        gateway.stop_dsh(false).await.unwrap();
    }
}
