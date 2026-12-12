use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_SHARED_PORT: u16 = 43721;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientId {
    #[default]
    Codex,
    Claude,
    /// Antigravity CLI (`agy`). The wire name stays `agy`: `antigravity` in
    /// the journal already means the app's own logs.
    Agy,
    Grok,
    Dsh,
    /// pi, the coding agent. Each of its providers speaks a protocol of its
    /// own, any of the four, and pi reaches them all through one node.
    Pi,
}
impl ClientId {
    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
            Self::Agy => "Antigravity",
            Self::Grok => "Grok Build",
            Self::Dsh => "DeepSeek Harness",
            Self::Pi => "pi",
        }
    }
    /// The platform a client's calls are filed under in the usage ledger.
    /// Antigravity is one platform there, whichever way a call was seen: by
    /// this gateway, from the app's own server or from a CLI session.
    pub fn usage_name(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Agy => "antigravity",
            Self::Grok => "grok",
            Self::Dsh => "dsh",
            Self::Pi => "pi",
        }
    }
    pub fn address(self, port: u16) -> String {
        format!(
            "http://127.0.0.1:{port}{}",
            match self {
                Self::Codex | Self::Grok | Self::Dsh | Self::Pi => "/v1",
                Self::Claude | Self::Agy => "",
            }
        )
    }
    /// The file a gateway manages for its client. Antigravity has none and
    /// never asks: its gateway comes from the shell that starts it.
    pub fn config(self, home: &Path) -> PathBuf {
        if self == Self::Dsh {
            return home.join("profiles");
        }

        home.join(match self {
            Self::Claude => "settings.json",
            Self::Pi => "models.json",
            _ => "config.toml",
        })
    }
    /// The protocol of a provider that names none. pi's providers each name
    /// one: this is only what a new one starts with.
    pub fn default_protocol(self) -> super::provider_protocol::Protocol {
        use super::provider_protocol::Protocol;
        match self {
            Self::Codex | Self::Grok | Self::Pi => Protocol::Responses,
            Self::Claude => Protocol::Messages,
            Self::Agy => Protocol::GeminiNative,
            Self::Dsh => Protocol::ChatCompletions,
        }
    }
    /// Upstream statuses endless mode treats as risk control unless the
    /// provider lists its own. A 429 is a rate limit, which has its own wait.
    pub fn default_risk_codes(self) -> &'static [u16] {
        match self {
            Self::Claude => &[520],
            Self::Dsh => &[524],
            Self::Codex | Self::Agy | Self::Grok | Self::Pi => &[],
        }
    }
    pub fn accepts_protocol(self, protocol: super::provider_protocol::Protocol) -> bool {
        self == Self::Pi
            || self.default_protocol() == protocol
            || (self == Self::Grok && protocol != super::provider_protocol::Protocol::GeminiNative)
    }
    /// Whether the client's providers may speak Gemini's protocol, so that
    /// the client is spoken to at Gemini's paths.
    pub fn speaks_gemini(self) -> bool {
        self.accepts_protocol(super::provider_protocol::Protocol::GeminiNative)
    }
    /// Whether the client's providers may speak a protocol besides Gemini's,
    /// so that the client is spoken to under `/v1`.
    pub fn speaks_standard(self) -> bool {
        use super::provider_protocol::Protocol;
        [
            Protocol::Responses,
            Protocol::ChatCompletions,
            Protocol::Messages,
        ]
        .into_iter()
        .any(|protocol| self.accepts_protocol(protocol))
    }
}

/// The address pi is given for a model of `protocol`, as its SDK for that
/// protocol joins the rest of the path to it: OpenAI's two under `/v1`,
/// Anthropic's at the root, Gemini's under `/v1beta`.
// The node that carries these is written once pi's takeover is.
#[cfg_attr(not(test), allow(dead_code))]
pub fn pi_address(port: u16, protocol: super::provider_protocol::Protocol) -> String {
    use super::provider_protocol::Protocol;
    format!(
        "http://127.0.0.1:{port}{}",
        match protocol {
            Protocol::Responses | Protocol::ChatCompletions => "/v1",
            Protocol::Messages => "",
            Protocol::GeminiNative => "/v1beta",
        }
    )
}

pub fn loopback_address(base: &str) -> bool {
    url::Url::parse(base)
        .ok()
        .is_some_and(|url| match url.host() {
            Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
            Some(url::Host::Ipv4(host)) => host.is_loopback(),
            Some(url::Host::Ipv6(host)) => host.is_loopback(),
            None => false,
        })
}

pub fn claude_home() -> String {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".claude"))
        .to_string_lossy()
        .into_owned()
}

pub fn grok_home() -> String {
    std::env::var_os("GROK_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".grok"))
        .to_string_lossy()
        .into_owned()
}
pub fn dsh_home() -> String {
    std::env::var_os("DSH_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".dsh"))
        .to_string_lossy()
        .into_owned()
}
/// pi's agent directory, where it keeps `models.json`, `auth.json` and
/// `settings.json`: `PI_CODING_AGENT_DIR`, or `~/.pi/agent`.
pub fn pi_home() -> String {
    pi_home_from(std::env::var_os("PI_CODING_AGENT_DIR"), dirs::home_dir())
}
fn pi_home_from(variable: Option<std::ffi::OsString>, home: Option<PathBuf>) -> String {
    variable
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.unwrap_or_default().join(".pi").join("agent"))
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::provider_protocol::Protocol;

    #[test]
    fn pi_is_named_addressed_and_takes_every_protocol() {
        let pi = ClientId::Pi;
        assert_eq!(serde_json::to_value(pi).unwrap(), "pi");
        assert_eq!(serde_json::from_value::<ClientId>("pi".into()).unwrap(), pi);
        assert_eq!((pi.name(), pi.usage_name()), ("pi", "pi"));
        assert_eq!(pi.address(43721), "http://127.0.0.1:43721/v1");
        assert_eq!(
            pi.config(Path::new("/fixture/agent")),
            Path::new("/fixture/agent/models.json")
        );
        assert_eq!(pi.default_protocol(), Protocol::Responses);
        assert!(pi.default_risk_codes().is_empty());
        for protocol in [
            Protocol::Responses,
            Protocol::ChatCompletions,
            Protocol::Messages,
            Protocol::GeminiNative,
        ] {
            assert!(pi.accepts_protocol(protocol), "{protocol:?}");
        }
        assert!(pi.speaks_gemini() && pi.speaks_standard());
        // Every other client is spoken to as it was.
        assert!(ClientId::Agy.speaks_gemini() && !ClientId::Agy.speaks_standard());
        for client in [
            ClientId::Codex,
            ClientId::Claude,
            ClientId::Grok,
            ClientId::Dsh,
        ] {
            assert!(!client.speaks_gemini() && client.speaks_standard());
        }
    }

    #[test]
    fn pi_models_are_addressed_by_their_protocol() {
        assert_eq!(
            pi_address(43721, Protocol::Responses),
            "http://127.0.0.1:43721/v1"
        );
        assert_eq!(
            pi_address(43721, Protocol::ChatCompletions),
            "http://127.0.0.1:43721/v1"
        );
        assert_eq!(
            pi_address(43721, Protocol::Messages),
            "http://127.0.0.1:43721"
        );
        assert_eq!(
            pi_address(43721, Protocol::GeminiNative),
            "http://127.0.0.1:43721/v1beta"
        );
    }

    #[test]
    fn pi_home_is_its_variable_or_the_agent_directory() {
        let home = Some(PathBuf::from("/fixture/home"));
        let agent = PathBuf::from("/fixture/home").join(".pi").join("agent");
        assert_eq!(
            pi_home_from(Some("/fixture/pi".into()), home.clone()),
            "/fixture/pi"
        );
        assert_eq!(pi_home_from(None, home.clone()), agent.to_string_lossy());
        // An empty variable names no directory.
        assert_eq!(pi_home_from(Some("".into()), home), agent.to_string_lossy());
    }
}
