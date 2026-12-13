//! The providers CC Switch keeps, as pi's gateway could take them in. CC
//! Switch keeps a card for each provider of each app in
//! `~/.cc-switch/cc-switch.db`, and kept them in `config.json` before it had
//! one. A card's settings are its app's own configuration, so each is read
//! the way that app reads it, and only those whose protocol can be told are
//! listed. Nothing of CC Switch's is written: the database is opened
//! read-only and leaves no file beside it.
use super::*;
use rusqlite::OpenFlags;
use toml_edit::{DocumentMut, Item};

/// The apps whose cards are read, by CC Switch's id for each, with the name
/// shown for it; in the order they are listed.
const APPS: [(&str, &str); 18] = [
    ("claude", "Claude Code"),
    ("claude-desktop", "Claude Desktop"),
    ("codex", "Codex"),
    ("gemini", "Gemini CLI"),
    ("grokbuild", "Grok Build"),
    ("agy", "Antigravity"),
    ("pi", "pi"),
    ("omp", "Oh My Pi"),
    ("opencode", "OpenCode"),
    ("openclaw", "OpenClaw"),
    ("hermes", "Hermes"),
    ("mcode", "MiniMax Code"),
    ("dsh", "DSH"),
    ("kimi", "Kimi Code"),
    ("qoder", "Qoder CLI"),
    ("copilot", "Copilot CLI"),
    ("workbuddy", "WorkBuddy"),
    ("zcode", "ZCode"),
];

/// One card of CC Switch's.
struct Card {
    id: String,
    /// CC Switch's id of the app it is for.
    app: String,
    name: String,
    settings: Value,
    meta: Value,
    category: Option<String>,
    /// Where CC Switch lists it among its app's: its place, then when it was
    /// added.
    order: (Option<i64>, Option<i64>),
}

/// The items the cards CC Switch keeps in `dir` make; none when CC Switch is
/// not there.
pub(super) fn candidates(
    dir: &Path,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<Vec<Candidate>>> {
    let Some(mut cards) = cards(dir)? else {
        return Ok(None);
    };
    let rank = |card: &Card| APPS.iter().position(|(id, _)| *id == card.app);
    cards.sort_by(|a, b| {
        let place = |card: &Card| {
            (
                rank(card),
                card.order.0.is_none(),
                card.order.0,
                card.order.1,
            )
        };
        place(a).cmp(&place(b)).then_with(|| a.id.cmp(&b.id))
    });
    Ok(Some(
        cards
            .iter()
            .filter_map(|card| candidate(card, env))
            .collect(),
    ))
}

/// The cards under `dir`: from the database, or before there was one from
/// `config.json`; none when there is neither.
fn cards(dir: &Path) -> Result<Option<Vec<Card>>> {
    let database = dir.join("cc-switch.db");
    if database.is_file() {
        return database_cards(&database).map(Some);
    }
    match storage::read_user_optional(&dir.join("config.json"))? {
        Some(raw) => legacy_cards(&raw).map(Some),
        None => Ok(None),
    }
}

fn database_cards(path: &Path) -> Result<Vec<Card>> {
    let unreadable = || {
        AppError::new(
            code::CONFIG,
            "CC Switch 的数据库无法读取，未列出其中的供应商",
        )
    };
    let db = open(path).ok_or_else(unreadable)?;
    // Columns are read by name: an older database lacks some.
    let mut query = db
        .prepare("SELECT * FROM providers")
        .map_err(|_| unreadable())?;
    let rows = query
        .query_map([], |row| {
            let text = |name: &str| row.get::<_, Option<String>>(name).ok().flatten();
            let number = |name: &str| row.get::<_, Option<i64>>(name).ok().flatten();
            let json = |name: &str| {
                text(name)
                    .and_then(|text| serde_json::from_str(&text).ok())
                    .unwrap_or_default()
            };
            // A card is told from the others by its id: one with no id to
            // read is left out.
            let Some(id) = text("id") else {
                return Ok(None);
            };
            Ok(Some(Card {
                id,
                app: text("app_type").unwrap_or_default(),
                name: text("name").unwrap_or_default(),
                settings: json("settings_config"),
                meta: json("meta"),
                category: text("category"),
                order: (number("sort_index"), number("created_at")),
            }))
        })
        .map_err(|_| unreadable())?;
    let cards = rows
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| unreadable())?;
    Ok(cards.into_iter().flatten().collect())
}

/// Opens CC Switch's database without writing to it or beside it. CC Switch
/// keeps it in WAL mode: while its log is there it is read through the log,
/// with the log's shared index opened read-only too; without one the file is
/// whole, and is opened immutable so that SQLite makes no file beside it.
fn open(path: &Path) -> Option<rusqlite::Connection> {
    let live = ["db-wal", "db-shm"]
        .iter()
        .all(|kind| path.with_extension(kind).is_file());
    let mut uri = url::Url::from_file_path(path).ok()?;
    uri.set_query(Some(if live {
        "mode=ro&readonly_shm=1"
    } else {
        "mode=ro&immutable=1"
    }));
    let db = rusqlite::Connection::open_with_flags(
        uri.as_str(),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    db.busy_timeout(Duration::from_secs(1)).ok()?;
    Some(db)
}

/// The cards of CC Switch's `config.json`: a section for each app, holding
/// its cards by id.
fn legacy_cards(raw: &[u8]) -> Result<Vec<Card>> {
    let unreadable = || {
        AppError::new(
            code::CONFIG,
            "CC Switch 的 config.json 无法解析，未列出其中的供应商",
        )
    };
    let text = std::str::from_utf8(raw).map_err(|_| unreadable())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let value: Value = serde_json::from_str(text).map_err(|_| unreadable())?;
    let apps = value.as_object().ok_or_else(unreadable)?;
    let mut cards = Vec::new();
    for (app, section) in apps {
        let Some(providers) = section.get("providers").and_then(Value::as_object) else {
            continue;
        };
        for (id, card) in providers {
            let field = |key: &str| card.get(key).cloned().unwrap_or_default();
            cards.push(Card {
                id: id.clone(),
                app: app.clone(),
                name: field("name").as_str().unwrap_or_default().to_owned(),
                settings: field("settingsConfig"),
                meta: field("meta"),
                category: field("category").as_str().map(str::to_owned),
                order: (field("sortIndex").as_i64(), field("createdAt").as_i64()),
            });
        }
    }
    Ok(cards)
}

/// What a card says of its provider, read the way its app reads it.
#[derive(Debug, Default, PartialEq)]
struct Read {
    base_url: Option<String>,
    key: Option<String>,
    protocol: Protocol,
    /// Messages only: the key goes as a bearer token.
    bearer: bool,
    models: Vec<String>,
    /// pi's own headers, as its `models.json` writes them.
    headers: Map<String, Value>,
}

/// The item `card` makes; none for an app or a protocol that cannot be told,
/// and for a card with nothing to bring: an app's own sign-in, or one of
/// Vela's nodes in pi's `models.json`.
fn candidate(card: &Card, env: &dyn Fn(&str) -> Option<String>) -> Option<Candidate> {
    let &(app, platform) = APPS.iter().find(|(id, _)| *id == card.app)?;
    let signed_in = card.category.as_deref() == Some("official")
        || text(&card.meta, &["/providerType"]).is_some();
    if signed_in || (app == "pi" && MANAGED.contains(&card.id.as_str())) {
        return None;
    }
    let read = read(app, &card.settings, &card.meta)?;
    let base_url = read.base_url?;
    let name = [card.name.trim(), card.id.trim()]
        .into_iter()
        .find(|name| !name.is_empty())
        .unwrap_or(platform)
        .to_owned();
    let item = PiImportItem {
        id: format!("ccswitch:{app}/{}", card.id),
        source: PiImportSource::CcSwitch,
        app: Some(platform.to_owned()),
        name,
        base_url: String::new(),
        protocol: read.protocol,
        models: read.models,
        status: PiImportStatus::Unsupported,
        reason: None,
    };
    // pi's own keys and headers may stand for a variable or a command, as
    // in its `models.json`; other apps' are taken as they are.
    if matches!(app, "pi" | "omp") {
        let key = credential(read.key.map(Value::String).as_ref(), env);
        return Some(pi_like(
            item,
            platform,
            base_url,
            read.bearer,
            &read.headers,
            &key,
            env,
        ));
    }
    let key = read.key.ok_or_else(|| "未配置 Key".to_owned());
    let connection = Connection {
        protocol: read.protocol,
        headers: BTreeMap::new(),
        query: BTreeMap::new(),
        messages_auth: (read.bearer && read.protocol == Protocol::Messages)
            .then_some(MessagesAuth::Bearer),
    };
    Some(found(item, platform, base_url, &key, connection))
}

/// The first of the texts at `pointers` in `value` that is not blank.
fn text(value: &Value, pointers: &[&str]) -> Option<String> {
    pointers.iter().find_map(|pointer| {
        Some(value.pointer(pointer)?.as_str()?.trim())
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    })
}

/// The model ids at `pointer`: a list of ids, or of objects naming theirs in
/// `field`; or an object keyed by them, whose values may name theirs in
/// `field`.
fn models(value: &Value, pointer: &str, field: &str) -> Vec<String> {
    let id = |value: &Value| value.get(field).and_then(Value::as_str).map(str::to_owned);
    match value.pointer(pointer) {
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(|model| model.as_str().map(str::to_owned).or_else(|| id(model)))
            .collect(),
        Some(Value::Object(map)) => map
            .iter()
            .map(|(key, model)| id(model).unwrap_or_else(|| key.clone()))
            .collect(),
        _ => Vec::new(),
    }
}

/// `models`, trimmed, without blanks or repeats.
fn distinct(models: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = Vec::new();
    for model in models {
        let model = model.trim();
        if !model.is_empty() && !seen.iter().any(|m: &String| m == model) {
            seen.push(model.to_owned());
        }
    }
    seen
}

/// A protocol as CC Switch names one in `apiFormat`, the way its links name
/// it (`crate::links`).
fn api_format(value: &str) -> Option<Protocol> {
    Some(match value {
        "openai_responses" | "responses" => Protocol::Responses,
        "openai_chat" | "chat_completions" => Protocol::ChatCompletions,
        "anthropic" | "messages" => Protocol::Messages,
        "gemini_native" => Protocol::GeminiNative,
        _ => return None,
    })
}

/// Codex's `wire_api`, and CC Switch's `apiFormat` of a Codex card, as CC
/// Switch reads them: Chat Completions and Messages by their several names,
/// Responses otherwise.
fn wire_api(value: &str) -> Protocol {
    match value.trim().to_ascii_lowercase().as_str() {
        "chat"
        | "chat_completions"
        | "chat-completions"
        | "openai_chat"
        | "openai-chat"
        | "openai_chat_completions" => Protocol::ChatCompletions,
        "anthropic" | "anthropic_messages" | "anthropic-messages" | "messages" | "claude" => {
            Protocol::Messages
        }
        _ => Protocol::Responses,
    }
}

/// What a card of `app` says, from its `settings` and CC Switch's `meta` of
/// it; none where the protocol cannot be told.
fn read(app: &str, settings: &Value, meta: &Value) -> Option<Read> {
    let s = settings;
    let at = |pointers: &[&str]| text(s, pointers);
    let format = text(meta, &["/apiFormat"]);
    Some(match app {
        // Claude Code's own environment; `apiFormat` names what the upstream
        // speaks where CC Switch's router turns Messages into it.
        "claude" | "claude-desktop" => {
            let token = at(&["/env/ANTHROPIC_AUTH_TOKEN"]);
            let format = format.or_else(|| at(&["/api_format"]));
            let compat = match s.get("openrouter_compat_mode") {
                Some(Value::Bool(on)) => *on,
                Some(Value::Number(n)) => n.as_i64().is_some_and(|n| n != 0),
                Some(Value::String(on)) => matches!(on.trim(), "true" | "1"),
                _ => false,
            };
            Read {
                base_url: at(&["/env/ANTHROPIC_BASE_URL"]),
                bearer: token.is_some(),
                key: token.or_else(|| at(&["/env/ANTHROPIC_API_KEY"])),
                protocol: match format {
                    Some(format) => api_format(&format).unwrap_or(Protocol::Messages),
                    None if compat => Protocol::ChatCompletions,
                    None => Protocol::Messages,
                },
                models: distinct(
                    [
                        "/env/ANTHROPIC_MODEL",
                        "/env/ANTHROPIC_DEFAULT_OPUS_MODEL",
                        "/env/ANTHROPIC_DEFAULT_SONNET_MODEL",
                        "/env/ANTHROPIC_DEFAULT_HAIKU_MODEL",
                        "/env/ANTHROPIC_DEFAULT_FABLE_MODEL",
                        "/env/ANTHROPIC_SMALL_FAST_MODEL",
                    ]
                    .iter()
                    .filter_map(|pointer| at(&[pointer])),
                ),
                ..Read::default()
            }
        }
        "codex" => {
            let config = at(&["/config"])
                .and_then(|config| config.parse::<DocumentMut>().ok())
                .unwrap_or_default();
            // The active provider's, or else the top level's.
            let active = config.get("model_provider").and_then(Item::as_str);
            let field = |key: &str| {
                active
                    .and_then(|id| config.get("model_providers")?.get(id)?.get(key))
                    .or_else(|| config.get(key))
                    .and_then(Item::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
            };
            let format = format
                .or_else(|| at(&["/api_format", "/apiFormat"]))
                .or_else(|| field("wire_api"));
            Read {
                base_url: field("base_url"),
                key: at(&["/auth/OPENAI_API_KEY"]).or_else(|| field("experimental_bearer_token")),
                protocol: format.as_deref().map_or(Protocol::Responses, wire_api),
                models: distinct(
                    config
                        .get("model")
                        .and_then(Item::as_str)
                        .map(str::to_owned),
                ),
                ..Read::default()
            }
        }
        // The model table `[models] default` names.
        "grokbuild" => {
            let config: DocumentMut = at(&["/config"])?.parse().ok()?;
            let default = config.get("models")?.get("default")?.as_str()?.trim();
            let table = config.get("model")?.get(default)?;
            let field = |key: &str| {
                table
                    .get(key)
                    .and_then(Item::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
            };
            let protocol = match format {
                Some(format) => api_format(&format)?,
                None => match field("api_backend")?.as_str() {
                    "responses" => Protocol::Responses,
                    "chat_completions" | "chat" => Protocol::ChatCompletions,
                    "messages" | "anthropic" => Protocol::Messages,
                    _ => return None,
                },
            };
            Read {
                base_url: field("base_url"),
                key: field("api_key"),
                protocol,
                models: distinct(field("model")),
                ..Read::default()
            }
        }
        // Gemini CLI's environment; Antigravity's cards add the protocol
        // and models of its gateway.
        "gemini" | "agy" => Read {
            base_url: at(&["/env/GOOGLE_GEMINI_BASE_URL"]),
            key: at(&["/env/GEMINI_API_KEY", "/env/GOOGLE_API_KEY"]),
            protocol: if app == "agy" && at(&["/gateway/wireProtocol"]).as_deref() == Some("openai")
            {
                Protocol::ChatCompletions
            } else {
                Protocol::GeminiNative
            },
            models: distinct(if app == "agy" {
                models(s, "/gateway/models", "id")
            } else {
                at(&["/env/GEMINI_MODEL"]).into_iter().collect()
            }),
            ..Read::default()
        },
        // A node of pi's `models.json`, or of a file written like it.
        "pi" | "omp" | "openclaw" => Read {
            base_url: at(&["/baseUrl"]),
            key: at(&["/apiKey"]),
            protocol: models::protocol(&at(&["/api"])?)?,
            bearer: s.get("authHeader").and_then(Value::as_bool) == Some(true),
            models: distinct(models(s, "/models", "id")),
            headers: s
                .get("headers")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
        },
        "mcode" | "dsh" => Read {
            base_url: at(&["/options/baseURL"]),
            key: at(&["/options/apiKey"]),
            protocol: models::protocol(&at(&["/api"])?)?,
            models: distinct(models(s, "/models", "id")),
            ..Read::default()
        },
        "opencode" | "zcode" => Read {
            base_url: at(&["/options/baseURL"]),
            key: at(&["/options/apiKey"]),
            protocol: match (app, at(&["/npm", "/kind"])?.as_str()) {
                ("opencode", "@ai-sdk/anthropic") | ("zcode", "anthropic") => Protocol::Messages,
                ("opencode", "@ai-sdk/openai-compatible") | ("zcode", "openai-compatible") => {
                    Protocol::ChatCompletions
                }
                ("opencode", "@ai-sdk/openai") | ("zcode", "openai") => Protocol::Responses,
                ("opencode", "@ai-sdk/google") => Protocol::GeminiNative,
                _ => return None,
            },
            models: distinct(models(s, "/models", "id")),
            ..Read::default()
        },
        "hermes" => Read {
            base_url: at(&["/base_url"]),
            key: at(&["/api_key"]),
            protocol: match at(&["/api_mode"])?.as_str() {
                "anthropic_messages" => Protocol::Messages,
                "chat_completions" => Protocol::ChatCompletions,
                "codex_responses" => Protocol::Responses,
                _ => return None,
            },
            models: distinct(models(s, "/models", "id")),
            ..Read::default()
        },
        // Kimi keys its models by card; each names the model it asks for.
        "kimi" => Read {
            base_url: at(&["/provider/base_url"]),
            key: at(&["/provider/api_key"]),
            protocol: match at(&["/provider/type"])?.as_str() {
                "anthropic" => Protocol::Messages,
                "openai" => Protocol::ChatCompletions,
                "openai_responses" => Protocol::Responses,
                "google-genai" => Protocol::GeminiNative,
                _ => return None,
            },
            models: distinct(models(s, "/models", "model")),
            ..Read::default()
        },
        "qoder" => Read {
            base_url: at(&["/baseUrl"]),
            key: at(&["/apiKey"]),
            protocol: match at(&["/protocol"])?.as_str() {
                "anthropic" => Protocol::Messages,
                "openai" => Protocol::ChatCompletions,
                "openai-responses" => Protocol::Responses,
                _ => return None,
            },
            models: distinct(
                at(&["/model"])
                    .into_iter()
                    .chain(models(s, "/models", "model")),
            ),
            ..Read::default()
        },
        "copilot" => {
            let token = at(&["/provider/bearerToken"]);
            let api_key = at(&["/provider/apiKey"]);
            Read {
                base_url: at(&["/provider/baseUrl"]),
                bearer: api_key.is_none() && token.is_some(),
                key: api_key.or(token),
                protocol: match at(&["/provider/type"])?.as_str() {
                    "anthropic" => Protocol::Messages,
                    "openai" => match at(&["/provider/wireApi"]).as_deref() {
                        Some("responses") => Protocol::Responses,
                        None | Some("completions") => Protocol::ChatCompletions,
                        Some(_) => return None,
                    },
                    _ => return None,
                },
                models: distinct(models(s, "/models", "id")),
                ..Read::default()
            }
        }
        // A custom model of WorkBuddy's: its address is the whole Chat
        // Completions endpoint.
        "workbuddy" => Read {
            base_url: at(&["/url"]),
            key: at(&["/apiKey"]),
            protocol: Protocol::ChatCompletions,
            models: distinct(models(s, "/models", "id")),
            ..Read::default()
        },
        _ => return None,
    })
}
