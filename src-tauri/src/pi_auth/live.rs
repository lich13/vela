//! pi's `auth.json`: read whole, and written one provider's login at a time
//! with every other byte kept. pi writes it in place under a lock of its own
//! (`proper-lockfile`: the directory `auth.json.lock` beside the file's real
//! path), reads it again whenever it changed, and takes a login that is
//! there for the provider before any other.
use super::identity::Credential;
use crate::{
    errors::code,
    gateway::claude_config,
    storage::{self, AppError, Result},
};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(crate) const AUTH_FILE: &str = "auth.json";
pub(crate) const VAULT_FILE: &str = "pi-accounts.json";
/// The largest `auth.json` that is read: Copilot keeps the models of its
/// account there too.
const AUTH_LIMIT: u64 = 4 * 1024 * 1024;
/// The provider of Vela's own gateway node. A login under that name would
/// stand in for the node's key, so none is kept or written here.
pub(crate) const GATEWAY_PROVIDER: &str = "vela";

/// Where pi keeps its logins and Vela the accounts saved from them.
#[derive(Clone, Debug)]
pub(crate) struct Paths {
    pub auth: PathBuf,
    pub data_dir: PathBuf,
}
impl Paths {
    /// `home` is pi's agent directory.
    pub fn new(home: &Path, data_dir: &Path) -> Self {
        Self {
            auth: home.join(AUTH_FILE),
            data_dir: data_dir.to_path_buf(),
        }
    }
    pub fn vault_file(&self) -> PathBuf {
        self.data_dir.join(VAULT_FILE)
    }
    /// pi's agent directory, where its lock is made.
    pub fn home(&self) -> &Path {
        self.auth.parent().unwrap_or(Path::new("."))
    }
}

/// pi's `auth.json`. Everything that changes it goes through one, so that
/// what is tested never touches a real one.
pub(crate) trait AuthFile: Send + Sync {
    /// The whole file; `None` where there is none.
    fn read(&self) -> Result<Option<Vec<u8>>>;
    /// Puts `bytes` in place of the file if it still has the revision
    /// `expected`; written to the file's real path, as pi writes it.
    fn write(&self, bytes: &[u8], expected: &str) -> Result<()>;
    /// What changes whenever the file may have.
    fn stamp(&self) -> Result<String>;
}
pub(crate) struct File {
    path: PathBuf,
}
impl File {
    pub fn new(paths: &Paths) -> Self {
        Self {
            path: paths.auth.clone(),
        }
    }
}
impl AuthFile for File {
    fn read(&self) -> Result<Option<Vec<u8>>> {
        storage::read_user_bounded(&self.path, AUTH_LIMIT)
    }
    fn write(&self, bytes: &[u8], expected: &str) -> Result<()> {
        storage::atomic_write_user(&self.path, bytes, Some(expected))
    }
    fn stamp(&self) -> Result<String> {
        Ok(match storage::user_file_stamp(&self.path, AUTH_LIMIT)? {
            storage::UserPathStamp::Missing => "missing".to_owned(),
            storage::UserPathStamp::File(st) => format!(
                "{}:{}:{}:{:?}:{:?}",
                st.len, st.modified_sec, st.modified_nsec, st.file, st.owner_uid
            ),
        })
    }
}

/// What `auth.json` was found to hold.
pub(crate) enum Logins {
    /// Every member, in order of provider; one that is no login pi takes is
    /// `None`. A file that is not there holds none.
    Read(Vec<(String, Option<Credential>)>),
    /// Caught half written, as pi writes it in place, or not a JSON object
    /// at all: nothing can be told from it.
    Unreadable,
}
pub(crate) fn logins(raw: Option<&[u8]>) -> Logins {
    let Some(raw) = raw else {
        return Logins::Read(Vec::new());
    };
    // pi reads the file as strict JSON, and so is it read here.
    let Ok(Value::Object(members)) = serde_json::from_slice::<Value>(raw) else {
        return Logins::Unreadable;
    };
    Logins::Read(
        members
            .into_iter()
            .map(|(provider, value)| {
                let credential = Credential::parse(value);
                (provider, credential)
            })
            .collect(),
    )
}

pub(crate) fn unreadable() -> AppError {
    AppError::new(code::AUTH, "pi 的 auth.json 无法完整读取，未切换")
}
/// The text of `auth.json` with `credential`, a login's text, as the login
/// of `provider`, and every other byte as `raw` has it. A file that is not
/// there is made with that login alone.
pub(crate) fn planned(raw: Option<&[u8]>, provider: &str, credential: &str) -> Result<String> {
    let key = serde_json::to_string(provider).map_err(|_| unreadable())?;
    let Some(raw) = raw else {
        return Ok(format!("{{\n  {key}: {credential}\n}}\n"));
    };
    let text = std::str::from_utf8(raw).map_err(|_| unreadable())?;
    let _: serde::de::IgnoredAny = serde_json::from_str(text).map_err(|_| unreadable())?;
    let start = text.len() - text.trim_start().len();
    let members = claude_config::object(text, start, unreadable)?;
    let mut named = members.iter().filter(|member| member.key == provider);
    let (range, value) = match (named.next(), named.next()) {
        (Some(_), Some(_)) => {
            return Err(AppError::new(
                code::AUTH,
                "pi 的 auth.json 中该服务商有重复的登录，未切换",
            ))
        }
        (Some(member), None) => (member.span.clone(), credential.to_owned()),
        (None, _) => claude_config::insertion(
            text,
            start,
            &members,
            vec![(provider.to_owned(), credential.to_owned())],
        ),
    };
    let mut planned = text.to_owned();
    planned.replace_range(range, &value);
    Ok(planned)
}
/// Whether `raw` holds `credential` as the login of `provider`.
pub(crate) fn holds(raw: Option<&[u8]>, provider: &str, credential: &str) -> bool {
    match logins(raw) {
        Logins::Read(members) => members.iter().any(|(named, login)| {
            named == provider && login.as_ref().is_some_and(|login| login.text == credential)
        }),
        Logins::Unreadable => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_caught_half_written_tells_nothing_and_a_missing_one_holds_no_login() {
        assert!(matches!(logins(None), Logins::Read(members) if members.is_empty()));
        for raw in [
            "",
            " ",
            "{\"anthropic\": {\"type\": \"oau",
            "[]",
            "null",
            "{\"a\":1,}",
        ] {
            assert!(
                matches!(logins(Some(raw.as_bytes())), Logins::Unreadable),
                "{raw:?}"
            );
        }
        let raw = br#"{"anthropic": {"type": "api_key", "key": "k"}, "odd": {"type": "fixture"}}"#;
        let Logins::Read(members) = logins(Some(raw)) else {
            panic!("unread");
        };
        assert_eq!(members.len(), 2);
        assert!(members[0].1.is_some());
        assert_eq!(members[1].0, "odd");
        assert!(members[1].1.is_none());
    }

    #[test]
    fn one_login_is_put_in_and_every_other_byte_kept() {
        let raw = "{\r\n  \"zeta\": {\"type\":\"api_key\",   \"key\": \"z\"},\r\n  \"anthropic\": {\n    \"type\": \"oauth\",\n    \"access\": \"a\",\n    \"refresh\": \"r\",\n    \"expires\": 1\n  },\r\n  \"vela\": {\"type\": \"api_key\", \"key\": \"$$v\"}\r\n}\r\n";
        let login = r#"{"access":"b","expires":2,"refresh":"s","type":"oauth"}"#;
        let planned = planned(Some(raw.as_bytes()), "anthropic", login).unwrap();
        let (before, after) = raw.split_once("{\n    \"type\"").unwrap();
        let after = after.split_once("  },").unwrap().1;
        assert_eq!(planned, format!("{before}{login},{after}"));
        assert!(holds(Some(planned.as_bytes()), "anthropic", login));
        // A provider the file has no login for gets one after the others.
        let added = super::planned(Some(raw.as_bytes()), "xai", login).unwrap();
        assert!(added.starts_with(raw.trim_end_matches("\r\n}\r\n")));
        assert!(added.ends_with(&format!(",\r\n  \"xai\": {login}\r\n}}\r\n")));
        assert!(holds(Some(added.as_bytes()), "xai", login));
        let empty = super::planned(Some(b"{}"), "xai", login).unwrap();
        assert!(holds(Some(empty.as_bytes()), "xai", login));
        let made = super::planned(None, "xai", login).unwrap();
        assert!(holds(Some(made.as_bytes()), "xai", login));
        // What cannot be read whole, or names a provider twice, is not
        // written over.
        assert!(super::planned(Some(b"{\"xai\": "), "xai", login).is_err());
        let twice =
            br#"{"xai": {"type": "api_key", "key": "a"}, "xai": {"type": "api_key", "key": "b"}}"#;
        assert!(super::planned(Some(twice), "xai", login).is_err());
    }
}
