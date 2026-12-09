use crate::errors::code;
use crate::{
    gateway::ClientId,
    storage::{self, AppError, Result},
};
use serde::{
    de::{self, MapAccess, SeqAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use serde_json::Value;
use std::{fmt, path::Path};

#[path = "config_tree.rs"]
pub mod tree;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub client_id: ClientId,
    pub path: String,
    pub text: String,
    pub revision: String,
    pub guarded: bool,
    pub can_restore: bool,
}

// Deserialize every object explicitly: Value alone silently accepts duplicate keys.
struct Unique(Value);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Check;
        impl<'de> Visitor<'de> for Check {
            type Value = Unique;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("JSON 值")
            }
            fn visit_map<M: MapAccess<'de>>(
                self,
                mut m: M,
            ) -> std::result::Result<Unique, M::Error> {
                let Some(first_key) = m.next_key::<String>()? else {
                    return Ok(Unique(Value::Object(serde_json::Map::new())));
                };
                if first_key == "$serde_json::private::Number" {
                    let raw: String = m.next_value()?;
                    let num = raw
                        .parse::<serde_json::Number>()
                        .map_err(de::Error::custom)?;
                    return Ok(Unique(Value::Number(num)));
                }
                let mut map = serde_json::Map::with_capacity(m.size_hint().unwrap_or(0) + 1);
                let Unique(first_val) = m.next_value()?;
                map.insert(first_key, first_val);
                while let Some((k, Unique(v))) = m.next_entry::<String, Unique>()? {
                    if map.insert(k, v).is_some() {
                        return Err(de::Error::custom("配置包含重复字段"));
                    }
                }
                Ok(Unique(Value::Object(map)))
            }
            fn visit_seq<S: SeqAccess<'de>>(
                self,
                mut s: S,
            ) -> std::result::Result<Unique, S::Error> {
                let mut seq = Vec::with_capacity(s.size_hint().unwrap_or(0));
                while let Some(Unique(v)) = s.next_element::<Unique>()? {
                    seq.push(v);
                }
                Ok(Unique(Value::Array(seq)))
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> std::result::Result<Unique, E> {
                Ok(Unique(Value::Bool(v)))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<Unique, E> {
                Ok(Unique(Value::String(v.to_owned())))
            }
            fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<Unique, E> {
                Ok(Unique(Value::String(v)))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> std::result::Result<Unique, E> {
                Ok(Unique(Value::Number(v.into())))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> std::result::Result<Unique, E> {
                Ok(Unique(Value::Number(v.into())))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> std::result::Result<Unique, E> {
                serde_json::Number::from_f64(v)
                    .map(|n| Unique(Value::Number(n)))
                    .ok_or_else(|| de::Error::custom("JSON 数值无效"))
            }
            fn visit_unit<E: de::Error>(self) -> std::result::Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
        }
        d.deserialize_any(Check)
    }
}
fn json_error(e: serde_json::Error) -> AppError {
    // Parser errors can echo source values; return position without the payload.
    AppError {
        code: code::JSON.into(),
        message: if e.to_string().starts_with("配置包含重复字段") {
            "配置包含重复字段".into()
        } else {
            "JSON 格式无效".into()
        },
        line: Some(e.line()),
        column: Some(e.column()),
    }
}
pub(crate) fn parse_object(text: &str) -> Result<Value> {
    let Unique(v) = serde_json::from_str(text).map_err(json_error)?;
    if !v.is_object() {
        return Err(AppError::new(code::JSON, "配置根节点必须是对象"));
    }
    Ok(v)
}
pub fn validate(client: ClientId, text: &str) -> Result<()> {
    if client == ClientId::Codex {
        return crate::core::validate_config(text);
    }
    if client == ClientId::Grok {
        return crate::gateway::grok_config::validate(text);
    }
    let v = parse_object(text)?;
    let check = |path: &str, valid: fn(&Value) -> bool, label: &str| -> Result<()> {
        if v.pointer(path).is_some_and(|x| !valid(x)) {
            return Err(AppError::new(
                code::CONFIG_TYPE,
                &format!("{label}类型无效"),
            ));
        }
        Ok(())
    };

    for key in [
        "model",
        "language",
        "promptCacheTtl",
        "subagentPromptCacheTtl",
    ] {
        check(&format!("/{key}"), Value::is_string, key)?;
    }
    for key in [
        "env",
        "permissions",
        "sandbox",
        "attribution",
        "enabledPlugins",
        "hooks",
        "modelSettings",
    ] {
        check(&format!("/{key}"), Value::is_object, key)?;
    }
    for key in [
        "alwaysThinkingEnabled",
        "autoMemoryEnabled",
        "spinnerTipsEnabled",
        "showTurnDuration",
        "prefersReducedMotion",
    ] {
        check(&format!("/{key}"), Value::is_boolean, key)?;
    }
    check("/sandbox/enabled", Value::is_boolean, "沙箱")?;
    check("/permissions/defaultMode", Value::is_string, "权限模式")?;
    for key in ["allow", "ask", "deny", "additionalDirectories"] {
        check(
            &format!("/permissions/{key}"),
            |x| x.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
            "权限规则",
        )?;
    }
    for key in ["commit", "pr"] {
        check(&format!("/attribution/{key}"), Value::is_string, "署名")?;
    }
    if v.get("env")
        .and_then(Value::as_object)
        .is_some_and(|e| e.values().any(|x| !x.is_string()))
    {
        return Err(AppError::new(code::CONFIG_TYPE, "环境变量的值必须是字符串"));
    }
    Ok(())
}
pub(crate) struct RawDoc {
    pub path: String,
    pub text: String,
    pub revision: String,
    pub can_restore: bool,
    pub missing: bool,
}

pub(crate) const CONFIG_FILE_LIMIT: u64 = 16 * 1024 * 1024;

pub(crate) fn read_file_doc(
    path: &Path,
    backup_path: &Path,
    default_bytes: &[u8],
    require_existing_for_restore: bool,
) -> Result<RawDoc> {
    let raw = storage::read_user_bounded(path, CONFIG_FILE_LIMIT)?;
    let missing = raw.is_none();
    let revision = storage::revision(raw.as_deref());
    let text = String::from_utf8(raw.unwrap_or_else(|| default_bytes.to_vec()))
        .map_err(|_| AppError::new(code::UTF8, "配置必须使用 UTF-8 编码"))?;
    Ok(RawDoc {
        path: path.to_string_lossy().into(),
        text,
        revision,
        can_restore: (!require_existing_for_restore || !missing) && backup_path.is_file(),
        missing,
    })
}

pub(crate) fn read_backup_text(
    backup_path: &Path,
    missing_msg: &str,
    utf8_msg: &str,
) -> Result<String> {
    let bytes = storage::read_optional(backup_path)?
        .ok_or_else(|| AppError::new(code::RESTORE, missing_msg))?;
    String::from_utf8(bytes).map_err(|_| AppError::new(code::UTF8, utf8_msg))
}

pub(crate) fn save_file_doc(
    path: &Path,
    backup_path: &Path,
    text: &str,
    expected: &str,
    require_existing_msg: Option<&str>,
    conflict_msg: &str,
) -> Result<RawDoc> {
    let previous = storage::read_user_bounded(path, CONFIG_FILE_LIMIT)?;
    if let Some(msg) = require_existing_msg {
        if previous.is_none() {
            return Err(AppError::new(code::CONFIG, msg));
        }
    }
    if storage::revision(previous.as_deref()) != expected {
        return Err(AppError::new(code::CONFLICT, conflict_msg));
    }
    if let Some(bytes) = previous.as_ref() {
        storage::atomic_write(backup_path, bytes, None)?;
    }
    storage::atomic_write_user(path, text.as_bytes(), Some(expected))?;
    Ok(RawDoc {
        path: path.to_string_lossy().into(),
        text: text.to_owned(),
        revision: storage::digest(text.as_bytes()),
        can_restore: previous.is_some() || backup_path.is_file(),
        missing: false,
    })
}

fn backup(client: ClientId, data: &Path) -> std::path::PathBuf {
    data.join(if !matches!(client, ClientId::Claude) {
        "previous-config.toml"
    } else {
        "previous-settings.json"
    })
}
pub fn read(client: ClientId, home: &Path, data: &Path, guarded: bool) -> Result<Document> {
    let default_bytes: &[u8] = if matches!(client, ClientId::Claude) {
        b"{}\n"
    } else {
        b""
    };
    let doc = read_file_doc(
        &client.config(home),
        &backup(client, data),
        default_bytes,
        false,
    )?;
    Ok(Document {
        client_id: client,
        text: doc.text,
        revision: doc.revision,
        path: doc.path,
        guarded,
        can_restore: doc.can_restore,
    })
}
pub fn previous(client: ClientId, data: &Path) -> Result<String> {
    read_backup_text(
        &backup(client, data),
        "没有可恢复的配置",
        "历史配置不是 UTF-8",
    )
}
pub fn save(
    client: ClientId,
    home: &Path,
    data: &Path,
    text: &str,
    expected: &str,
    guarded: bool,
) -> Result<Document> {
    validate(client, text)?;
    let doc = save_file_doc(
        &client.config(home),
        &backup(client, data),
        text,
        expected,
        None,
        "配置已被其他程序修改，草稿已保留。请重新读取后合并",
    )?;
    Ok(Document {
        client_id: client,
        path: doc.path,
        text: doc.text,
        revision: doc.revision,
        guarded,
        can_restore: doc.can_restore,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_json_and_unknown_fields() {
        for text in [
            "[]",
            "{\"env\":[],\"env\":{}}",
            "{\"x\":{\"a\":1,\"a\":2}}",
            "{\"x\":1,}",
            "{\"env\":{\"KEY\":4}}",
            "{\"sandbox\":{\"enabled\":0}}",
            "{\"promptCacheTtl\":5}",
            "{\"promptCacheTtl\":true}",
            "{\"promptCacheTtl\":null}",
            "{\"promptCacheTtl\":{}}",
            "{\"subagentPromptCacheTtl\":300}",
            "{\"subagentPromptCacheTtl\":false}",
            "{\"subagentPromptCacheTtl\":null}",
            "{\"subagentPromptCacheTtl\":[]}",
        ] {
            assert!(validate(ClientId::Claude, text).is_err(), "{text}");
        }
        validate(ClientId::Claude, r#"{"future":{"zero":0,"empty":"","off":false},"env":{"X":"0"},"modelSettings":{"unknown":{"effortLevel":"future"}},"promptCacheTtl":"5m","subagentPromptCacheTtl":"1h"}"#).unwrap();
        validate(
            ClientId::Claude,
            r#"{"promptCacheTtl":"30m","subagentPromptCacheTtl":"future-ttl"}"#,
        )
        .unwrap();
        let error = validate(ClientId::Claude, "{\"env\": SECRET_TOKEN}").unwrap_err();
        assert!(!error.message.contains("SECRET_TOKEN"));
        assert!(error.line.is_some());
    }
    #[test]
    fn raw_roundtrip_conflict_and_backup_are_client_local() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("claude");
        let data = t.path().join("data");
        storage::private_dir(&data).unwrap();
        let text = "{\r\n  \"env\": {\"X\": \"0\"},\r\n  \"unknown\": false\r\n}\r\n";
        let first = save(ClientId::Claude, &home, &data, text, "missing", false).unwrap();
        assert_eq!(first.text, text);
        assert!(!first.can_restore);
        let next = save(ClientId::Claude, &home, &data, "{}", &first.revision, false).unwrap();
        assert!(next.can_restore);
        assert_eq!(previous(ClientId::Claude, &data).unwrap(), text);
        assert_eq!(
            save(ClientId::Claude, &home, &data, text, &first.revision, false)
                .err()
                .unwrap()
                .code,
            code::CONFLICT
        );
        assert!(!home.join("config.toml").exists());
        assert!(!home.join("auth.json").exists());
    }

    #[test]
    fn failed_backup_does_not_write_config_and_saved_files_are_private() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        let data = t.path().join("data");
        storage::private_dir(&data).unwrap();
        let first = save(ClientId::Claude, &home, &data, "{}\n", "missing", false).unwrap();
        std::fs::create_dir(backup(ClientId::Claude, &data)).unwrap();
        assert!(save(
            ClientId::Claude,
            &home,
            &data,
            "{\"language\":\"中文\"}",
            &first.revision,
            false
        )
        .is_err());
        assert_eq!(
            std::fs::read_to_string(home.join("settings.json")).unwrap(),
            first.text
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(home.join("settings.json"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
            assert_eq!(
                std::fs::metadata(&data).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_user_config_preserves_link_and_updates_target() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("claude");
        let dotfiles = t.path().join("dotfiles");
        let data = t.path().join("data");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&dotfiles).unwrap();
        storage::private_dir(&data).unwrap();
        let real = dotfiles.join("settings.json");
        let link = home.join("settings.json");
        std::fs::write(&real, "{\"language\":\"en\"}\n").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let doc = read(ClientId::Claude, &home, &data, false).unwrap();
        assert_eq!(doc.text, "{\"language\":\"en\"}\n");
        let saved = save(
            ClientId::Claude,
            &home,
            &data,
            "{\"language\":\"zh\"}\n",
            &doc.revision,
            false,
        )
        .unwrap();
        assert_eq!(saved.text, "{\"language\":\"zh\"}\n");
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(
            std::fs::read_to_string(&real).unwrap(),
            "{\"language\":\"zh\"}\n"
        );
    }

    #[test]
    fn file_doc_read_save_supports_files_between_2mb_and_16mb() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let backup = dir.path().join("backup.json");
        let pad = "a".repeat(2 * 1024 * 1024 + 4096);
        let large = format!("{{\"note\":\"{pad}\"}}\n");
        let initial = read_file_doc(&path, &backup, b"{}\n", false).unwrap();
        let saved =
            save_file_doc(&path, &backup, &large, &initial.revision, None, "conflict").unwrap();
        assert_eq!(saved.text.len(), large.len());
        let reread = read_file_doc(&path, &backup, b"{}\n", false).unwrap();
        assert_eq!(reread.text.len(), large.len());
        assert_eq!(reread.revision, saved.revision);
    }
}
