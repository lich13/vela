//! The latest version of each platform's CLI, from the public address its
//! own updater asks. Nothing identifies the user: no credential, no cookie.
use crate::gateway::ClientId;
use std::{sync::OnceLock, time::Duration};
use tokio::time::Instant;

/// How long one address has.
const ASK: Duration = Duration::from_secs(15);
/// The most an answer may be.
const LIMIT: u64 = 1 << 20;
const NPM: &str = "https://registry.npmjs.org/-/package/";

/// Which line of releases a CLI follows. Claude Code's are `latest` and
/// `stable`, Grok Build's `stable` and `alpha`; the others have one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Channel {
    #[default]
    Latest,
    Stable,
    Alpha,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Latest {
    pub version: semver::Version,
    /// The npm package it is published as, where the answer says.
    pub package: Option<String>,
}

/// The addresses that tell `client`'s latest version on `channel`. The
/// latest of Grok's alpha line is the higher of its alpha and its stable.
pub(super) fn addresses(client: ClientId, channel: Channel) -> Result<Vec<String>, &'static str> {
    Ok(match client {
        ClientId::Codex => vec![format!("{NPM}@openai/codex/dist-tags")],
        ClientId::Dsh => vec![format!("{NPM}@deepseek-ai/dsh/dist-tags")],
        ClientId::Claude => vec![format!(
            "https://downloads.claude.ai/claude-code-releases/{}",
            if channel == Channel::Stable {
                "stable"
            } else {
                "latest"
            }
        )],
        ClientId::Grok => match channel {
            Channel::Alpha => vec![
                "https://x.ai/cli/alpha".into(),
                "https://x.ai/cli/stable".into(),
            ],
            _ => vec!["https://x.ai/cli/stable".into()],
        },
        ClientId::Pi => vec!["https://pi.dev/api/latest-version".into()],
        ClientId::Agy => {
            let platform = agy_platform(std::env::consts::OS, std::env::consts::ARCH)
                .ok_or("此系统没有 agy 的发布版本")?;
            vec![format!(
                "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/{platform}.json"
            )]
        }
    })
}

/// agy's name for this system in its update manifests.
pub(super) fn agy_platform(os: &str, arch: &str) -> Option<&'static str> {
    Some(match (os, arch) {
        ("macos", "aarch64") => "darwin_arm64",
        ("macos", "x86_64") => "darwin_amd64",
        ("linux", "x86_64") => "linux_amd64",
        ("linux", "aarch64") => "linux_arm64",
        ("windows", "x86_64") => "windows_amd64",
        ("windows", "aarch64") => "windows_arm64",
        _ => return None,
    })
}

/// What the addresses of a channel told: the highest version of those that
/// answered, and why one did not, where one did not. With both, the latest
/// may be higher than the one told.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Told {
    pub latest: Option<Latest>,
    pub error: Option<&'static str>,
}

/// The latest version of `client`'s CLI, by `deadline` at the latest.
pub(super) async fn fetch(client: ClientId, channel: Channel, deadline: Instant) -> Told {
    let addresses = match addresses(client, channel) {
        Ok(addresses) => addresses,
        Err(error) => {
            return Told {
                latest: None,
                error: Some(error),
            }
        }
    };
    let answers = futures_util::future::join_all(addresses.iter().map(|address| async move {
        let body = get(address, deadline).await?;
        parse(client, &body).ok_or("最新版本的格式无法识别")
    }))
    .await;
    combined(answers)
}

/// The highest of `answers`, and the first error among them.
pub(super) fn combined(answers: Vec<Result<Latest, &'static str>>) -> Told {
    let mut told = Told::default();
    for answer in answers {
        match answer {
            Ok(latest)
                if told
                    .latest
                    .as_ref()
                    .is_none_or(|best| latest.version > best.version) =>
            {
                told.latest = Some(latest)
            }
            Ok(_) => {}
            Err(error) => told.error = told.error.or(Some(error)),
        }
    }
    if told.latest.is_none() {
        told.error = told.error.or(Some("无法获取最新版本"));
    }
    told
}

/// The client for these addresses: some answer through a redirect, which
/// is followed a few times and only to `https`.
fn client() -> Option<&'static reqwest::Client> {
    static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .https_only(true)
                .redirect(reqwest::redirect::Policy::limited(3))
                .connect_timeout(Duration::from_secs(10))
                .timeout(ASK)
                .user_agent(concat!("vela/", env!("CARGO_PKG_VERSION")))
                .build()
                .ok()
        })
        .as_ref()
}

async fn get(address: &str, deadline: Instant) -> Result<Vec<u8>, &'static str> {
    let client = client().ok_or("无法初始化网络请求")?;
    let asked = async {
        let mut response = client
            .get(address)
            .header(reqwest::header::ACCEPT, "application/json, text/plain")
            .send()
            .await
            .map_err(|_| "无法连接最新版本的发布地址")?;
        if !response.status().is_success() {
            return Err("最新版本的发布地址返回错误");
        }
        crate::download::body(
            &mut response,
            LIMIT,
            "最新版本的响应中断",
            "最新版本的响应过大",
        )
        .await
    };
    tokio::time::timeout_at(deadline, asked)
        .await
        .map_err(|_| "获取最新版本超时")?
}

pub(super) fn parse(client: ClientId, body: &[u8]) -> Option<Latest> {
    let plain = |version| Latest {
        version,
        package: None,
    };
    match client {
        ClientId::Codex | ClientId::Dsh => npm(body).map(plain),
        ClientId::Claude | ClientId::Grok => pointer(body).map(plain),
        ClientId::Pi => pi(body),
        ClientId::Agy => manifest(body).map(plain),
    }
}

fn semver_of(text: &str) -> Option<semver::Version> {
    let text = text.trim();
    (text.len() <= 64)
        .then(|| semver::Version::parse(text.trim_start_matches('v')).ok())
        .flatten()
}

/// npm's dist-tags: the `latest` tag, whatever its other tags say.
pub(super) fn npm(body: &[u8]) -> Option<semver::Version> {
    let tags: serde_json::Value = serde_json::from_slice(body).ok()?;
    semver_of(tags.get("latest")?.as_str()?)
}

/// A channel pointer: the version alone, as text.
pub(super) fn pointer(body: &[u8]) -> Option<semver::Version> {
    semver_of(std::str::from_utf8(body).ok()?)
}

/// pi's answer, with the package pi is published as now.
pub(super) fn pi(body: &[u8]) -> Option<Latest> {
    let answer: serde_json::Value = serde_json::from_slice(body).ok()?;
    if answer.get("ok").and_then(serde_json::Value::as_bool) == Some(false) {
        return None;
    }
    let version = semver_of(answer.get("version")?.as_str()?)?;
    static PACKAGE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^(?:@[a-z0-9][a-z0-9._-]*/)?[a-z0-9][a-z0-9._-]*$").unwrap()
    });
    let package = answer
        .get("packageName")
        .and_then(serde_json::Value::as_str)
        .filter(|name| name.len() <= 214 && PACKAGE.is_match(name))
        .map(str::to_owned);
    Some(Latest { version, package })
}

/// agy's update manifest.
pub(super) fn manifest(body: &[u8]) -> Option<semver::Version> {
    let manifest: serde_json::Value = serde_json::from_slice(body).ok()?;
    semver_of(manifest.get("version")?.as_str()?)
}
