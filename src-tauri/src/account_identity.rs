//! Private identity matching and credential replacement for saved profiles.
use super::*;

fn conflict() -> AppError {
    AppError::new(
        code::CONFLICT,
        "账号身份或扩展数据无法安全合并，原记录已保留",
    )
}

impl AuthInfo {
    pub(super) fn matches(&self, other: &Self) -> bool {
        if self.kind != other.kind || self.workspace != other.workspace {
            return false;
        }
        match (&self.principal, &other.principal) {
            (Some(a), Some(b)) => a.matches(b),
            (None, None) => self.identity == other.identity,
            _ => false,
        }
    }
}

/// Missing legacy user claims can match a subject, but must never bridge two
/// different stable users. More than one candidate is deliberately ambiguous.
/// A saved login that makes no sense is nobody's: it says so when it is
/// chosen, and keeps no other from being told.
fn matching(profiles: &[Profile], info: &AuthInfo) -> Result<Option<usize>> {
    let mut found = None;
    for (index, profile) in profiles.iter().enumerate() {
        if profile
            .cached()
            .info
            .as_ref()
            .is_ok_and(|saved| saved.matches(info))
        {
            if found.is_some() {
                return Err(conflict());
            }
            found = Some(index);
        }
    }
    Ok(found)
}

pub(super) fn merge_extensions(target: &mut Value, source: &Value) -> Result<()> {
    if let (Some(target), Some(source)) = (target.as_object_mut(), source.as_object()) {
        for (key, value) in source {
            if let Some(previous) = target.get_mut(key) {
                merge_extensions(previous, value)?;
            } else {
                target.insert(key.clone(), value.clone());
            }
        }
        Ok(())
    } else if target == source {
        Ok(())
    } else {
        Err(conflict())
    }
}

fn strip_owned_credentials(mut value: Value) -> Result<Value> {
    let root = value.as_object_mut().ok_or_else(conflict)?;
    for key in ["auth_mode", "OPENAI_API_KEY", "last_refresh"] {
        root.remove(key);
    }
    if let Some(tokens) = root.get_mut("tokens").and_then(Value::as_object_mut) {
        for key in ["access_token", "refresh_token", "id_token", "account_id"] {
            tokens.remove(key);
        }
        if tokens.is_empty() {
            root.remove("tokens");
        }
    }
    Ok(value)
}

/// Replace all credential-owned fields as a unit; preserve only compatible
/// unknown fields. Never combine new tokens with an old workspace or API key.
fn replace_auth_value(previous: &str, next_raw: &str, next_value: Value) -> Result<String> {
    let prev_value: Value = serde_json::from_str(previous).map_err(|_| conflict())?;
    let mut extra = strip_owned_credentials(prev_value)?;
    merge_extensions(&mut extra, &strip_owned_credentials(next_value.clone())?)?;
    let mut merged = next_value.clone();
    merge_extensions(&mut merged, &extra)?;
    if merged == next_value {
        Ok(next_raw.into())
    } else {
        serde_json::to_string_pretty(&merged).map_err(|_| conflict())
    }
}

pub(super) fn replace_profile(profile: &mut Profile, raw: &str) -> Result<()> {
    if raw.len() > 2 * 1024 * 1024 {
        return Err(AppError::new(code::AUTH, "凭据文件超过 2 MiB"));
    }
    let next_value: Value =
        serde_json::from_str(raw).map_err(|_| AppError::new(code::AUTH, "凭据不是有效的 JSON"))?;
    let info = auth_info_value(&next_value)?;
    let auth = replace_auth_value(&profile.auth, raw, next_value)?;
    let mut exchange = profile.exchange.clone();
    exchange::rebind_sources(&mut exchange, &profile.identity, &info.identity)?;
    profile.auth = auth;
    profile.identity = info.identity;
    profile.email = info.email;
    profile.updated_at = now();
    profile.exchange = exchange;
    profile.cache = std::sync::OnceLock::new();
    Ok(())
}

impl Core {
    pub(super) fn matching_profile(&self, info: &AuthInfo) -> Result<Option<usize>> {
        matching(&self.store.profiles, info)
    }
}
