use super::model::Delegated;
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
    /// The name the client goes by on the wire, as serde spells it.
    pub fn wire_name(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Agy => "agy",
            Self::Grok => "grok",
            Self::Dsh => "dsh",
            Self::Pi => "pi",
        }
    }
    /// The provider pi's gateway writes into pi's `models.json` to reach this
    /// client's gateway: `vela` for pi's own providers, `vela-<client>` for a
    /// link to another platform's.
    pub fn pi_node(self) -> &'static str {
        match self {
            Self::Pi => "vela",
            Self::Codex => "vela-codex",
            Self::Claude => "vela-claude",
            Self::Agy => "vela-agy",
            Self::Grok => "vela-grok",
            Self::Dsh => "vela-dsh",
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
    /// A provider's address as the client's own file is given it. Claude Code
    /// adds `/v1` on its own, so the `/v1` an address is kept with is left
    /// off, where putting it back gives the address as it is kept: one with a
    /// version further up its path, or Vertex AI's, cannot be told to Claude
    /// Code any other way and stays whole.
    pub fn direct_base(self, base: &str) -> String {
        if self != Self::Claude {
            return base.to_owned();
        }
        let Ok(url) = url::Url::parse(base) else {
            return base.to_owned();
        };
        let path = url.path().trim_end_matches('/');
        let Some(bare) = path.strip_suffix("/v1") else {
            return base.to_owned();
        };
        let mut direct = url.clone();
        direct.set_path(bare);
        let mut kept = direct.clone();
        super::model::normalize_api_path(&mut kept);
        if kept.path() != path {
            return base.to_owned();
        }
        direct.as_str().trim_end_matches('/').to_owned()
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
    /// Whether each of the client's providers keeps a connection of its own,
    /// with the protocol it speaks. The others' all speak their client's.
    pub(super) fn keeps_connections(self) -> bool {
        matches!(self, Self::Agy | Self::Grok | Self::Dsh | Self::Pi)
    }
    /// Whether a file of the client's names the one address and token it
    /// connects with, which the gateway takes over and gives back. Every
    /// other client is brought to the gateway in a way of its own.
    pub(super) fn connects_by_file(self) -> bool {
        matches!(self, Self::Codex | Self::Claude | Self::Grok)
    }
    /// Whether one of the client's providers may take its requests of `kind`
    /// over from the others.
    pub(super) fn delegates(self, kind: Delegated) -> bool {
        match kind {
            Delegated::Compaction | Delegated::Auxiliary => {
                matches!(self, Self::Codex | Self::Claude)
            }
            Delegated::WebSearch => self != Self::Pi,
            Delegated::WebFetch => self == Self::Dsh,
        }
    }
    /// Whether a provider may take over the client's conversations once they
    /// are compacted. pi's summaries name no conversation.
    pub(super) fn hands_over_compacted(self) -> bool {
        matches!(self, Self::Codex | Self::Claude)
    }
    /// Whether a provider may take over the client's new conversations.
    pub(super) fn hands_over_new(self) -> bool {
        self.hands_over_compacted() || self == Self::Pi
    }
    /// Whether this Vela links pi to the client's gateway: a server has no
    /// Antigravity.
    pub(super) fn linkable(self) -> bool {
        PI_LINKABLE.contains(&self) && (cfg!(feature = "desktop") || self != Self::Agy)
    }
}

/// The gateways pi can be linked to, in the order they are listed.
pub const PI_LINKABLE: [ClientId; 5] = [
    ClientId::Codex,
    ClientId::Claude,
    ClientId::Agy,
    ClientId::Grok,
    ClientId::Dsh,
];
/// Every node of pi's `models.json` that Vela manages: its own, then one
/// for each platform pi can be linked to.
pub const PI_NODES: [&str; 6] = [
    "vela",
    "vela-codex",
    "vela-claude",
    "vela-agy",
    "vela-grok",
    "vela-dsh",
];
/// The client whose gateway the node of pi's `models.json` named `name`
/// reaches, where that node is one Vela manages: pi for `vela`, Claude Code
/// for `vela-claude`, and so on.
pub fn pi_node_client(name: &str) -> Option<ClientId> {
    std::iter::once(ClientId::Pi)
        .chain(PI_LINKABLE)
        .find(|client| client.pi_node() == name)
}

/// The address pi is given for a model of `protocol`, as its SDK for that
/// protocol joins the rest of the path to it: OpenAI's two under `/v1`,
/// Anthropic's at the root, Gemini's under `/v1beta`.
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

/// The directory `variable` names, or `name` in the user's home.
fn home_or(variable: &str, name: &str) -> String {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(name))
        .to_string_lossy()
        .into_owned()
}
pub fn claude_home() -> String {
    home_or("CLAUDE_CONFIG_DIR", ".claude")
}
pub fn grok_home() -> String {
    home_or("GROK_HOME", ".grok")
}
pub fn dsh_home() -> String {
    home_or("DSH_HOME", ".dsh")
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
    fn claude_code_is_given_an_address_without_the_v1_it_adds_itself() {
        for (kept, direct) in [
            ("https://a.example.invalid/v1", "https://a.example.invalid"),
            ("https://a.example.invalid/v1/", "https://a.example.invalid"),
            (
                "https://a.example.invalid:8443/v1",
                "https://a.example.invalid:8443",
            ),
            (
                "https://a.example.invalid/anthropic/v1",
                "https://a.example.invalid/anthropic",
            ),
            (
                "https://a.example.invalid/api/anthropic/v1/",
                "https://a.example.invalid/api/anthropic",
            ),
            // Nothing to leave off.
            ("https://a.example.invalid", "https://a.example.invalid"),
            (
                "https://a.example.invalid/anthropic",
                "https://a.example.invalid/anthropic",
            ),
            (
                "https://a.example.invalid/v1beta",
                "https://a.example.invalid/v1beta",
            ),
            // A version further up the path: without its last segment the
            // address would not be read back as the one kept.
            (
                "https://a.example.invalid/v1/proxy",
                "https://a.example.invalid/v1/proxy",
            ),
            (
                "https://a.example.invalid/v2/site/v1",
                "https://a.example.invalid/v2/site/v1",
            ),
            (
                "https://a.example.invalid/messages/v1",
                "https://a.example.invalid/messages/v1",
            ),
            // Vertex AI.
            (
                "https://aiplatform.googleapis.com/v1/publishers/anthropic",
                "https://aiplatform.googleapis.com/v1/publishers/anthropic",
            ),
            (
                "https://us-east5-aiplatform.googleapis.com/v1/projects/fixture/locations/us-east5/publishers/anthropic",
                "https://us-east5-aiplatform.googleapis.com/v1/projects/fixture/locations/us-east5/publishers/anthropic",
            ),
            ("not an address", "not an address"),
        ] {
            assert_eq!(ClientId::Claude.direct_base(kept), direct, "{kept}");
            // What Claude Code is given is read back as the address kept.
            if let Ok(mut read) = url::Url::parse(direct) {
                let mut stored = url::Url::parse(kept).unwrap();
                crate::gateway::model::normalize_api_path(&mut read);
                crate::gateway::model::normalize_api_path(&mut stored);
                assert_eq!(read, stored, "{kept}");
            }
        }
        // Every other client adds nothing to the address it is given.
        for client in [
            ClientId::Codex,
            ClientId::Agy,
            ClientId::Grok,
            ClientId::Dsh,
            ClientId::Pi,
        ] {
            assert_eq!(
                client.direct_base("https://a.example.invalid/v1"),
                "https://a.example.invalid/v1"
            );
        }
    }

    #[test]
    fn each_node_vela_writes_into_pi_s_models_names_one_gateway() {
        let nodes: Vec<_> = std::iter::once(ClientId::Pi)
            .chain(PI_LINKABLE)
            .map(ClientId::pi_node)
            .collect();
        assert_eq!(nodes, PI_NODES);
        for client in std::iter::once(ClientId::Pi).chain(PI_LINKABLE) {
            assert_eq!(pi_node_client(client.pi_node()), Some(client));
            assert_eq!(serde_json::to_value(client).unwrap(), client.wire_name());
        }
        assert_eq!(pi_node_client("vela-pi"), None);
        assert_eq!(pi_node_client("VELA"), None);
        assert!(!PI_LINKABLE.contains(&ClientId::Pi));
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
