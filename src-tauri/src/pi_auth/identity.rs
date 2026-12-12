//! Whose a login in pi's `auth.json` is, as far as anything tells. Only
//! `openai-codex` names its account there; every other provider is told by
//! its token, by a secret that outlives renewals, or, for an Anthropic or a
//! Google AI Ultra subscription, by asking Anthropic or Google once with the
//! token as it is. What none of these tell is left to the continuity of the
//! logins (see `pi_auth`).
use crate::{claude_auth::live::account_key, core, storage};
use serde_json::{json, Value};

/// pi's provider of a Google AI Ultra subscription.
pub(crate) const GOOGLE: &str = "google-ai-ultra";
/// How long Google keeps a sign-in of Google AI Ultra in a coding agent:
/// past it pi has to `/login` again.
pub(crate) const GOOGLE_SIGN_IN: i64 = 7 * 24 * 60 * 60 * 1000;

/// pi's providers as it names them, in the order the accounts page lists
/// them: its subscriptions first, then the providers of API keys.
const PROVIDERS: &[(&str, &str)] = &[
    ("anthropic", "Anthropic"),
    ("openai-codex", "OpenAI Codex"),
    ("openai", "OpenAI"),
    ("github-copilot", "GitHub Copilot"),
    ("google-ai-ultra", "Google AI Ultra plan"),
    ("xai", "xAI"),
    ("kimi-coding", "Kimi For Coding"),
    ("meta", "Meta"),
    ("openrouter", "OpenRouter"),
    ("radius", "Radius"),
    ("amazon-bedrock", "Amazon Bedrock"),
    ("ant-ling", "Ant Ling"),
    ("azure", "Azure"),
    ("baseten", "Baseten"),
    ("cerebras", "Cerebras"),
    ("cloudflare-ai-gateway", "Cloudflare AI Gateway"),
    ("cloudflare-workers-ai", "Cloudflare Workers AI"),
    ("deepseek", "DeepSeek"),
    ("fireworks", "Fireworks"),
    ("google", "Google"),
    ("google-vertex", "Google Vertex AI"),
    ("groq", "Groq"),
    ("huggingface", "Hugging Face"),
    ("minimax", "MiniMax"),
    ("minimax-cn", "MiniMax CN"),
    ("mistral", "Mistral"),
    ("moonshotai", "Moonshot AI"),
    ("moonshotai-cn", "Moonshot AI CN"),
    ("nvidia", "NVIDIA"),
    ("opencode", "OpenCode Zen"),
    ("opencode-go", "OpenCode Go"),
    ("qwen-token-plan", "Qwen Token Plan Team"),
    ("qwen-token-plan-cn", "Qwen Token Plan Team CN"),
    ("qwen-token-plan-individual", "Qwen Token Plan Individual"),
    (
        "qwen-token-plan-individual-cn",
        "Qwen Token Plan Individual CN",
    ),
    ("together", "Together"),
    ("typesafe", "TypeSafe"),
    ("vercel-ai-gateway", "Vercel AI Gateway"),
    ("xiaomi", "Xiaomi"),
    ("xiaomi-token-plan-ams", "Xiaomi Token Plan AMS"),
    ("xiaomi-token-plan-cn", "Xiaomi Token Plan CN"),
    ("xiaomi-token-plan-sgp", "Xiaomi Token Plan SGP"),
    ("zai", "Z.AI"),
    ("zai-coding-cn", "Z.AI Coding CN"),
];
/// The name pi shows a provider under; one it does not build in, an
/// extension's or one of `models.json`, goes by its id.
pub(crate) fn label(provider: &str) -> String {
    PROVIDERS
        .iter()
        .find(|(id, _)| *id == provider)
        .map_or(provider, |(_, name)| *name)
        .to_owned()
}
/// Where a provider is listed: pi's own in their order, any other after
/// them by its id.
pub(crate) fn rank(provider: &str) -> (usize, String) {
    let place = PROVIDERS.iter().position(|(id, _)| *id == provider);
    (place.unwrap_or(PROVIDERS.len()), provider.to_owned())
}
/// Whether Vela reads a quota for the logins of `provider`.
pub(crate) fn quota(provider: &str) -> bool {
    matches!(provider, "anthropic" | "openai-codex")
}

/// What kind of login a credential is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Oauth,
    ApiKey,
}
/// One provider's member of `auth.json`, found to be a login pi takes.
#[derive(Clone, Debug)]
pub(crate) struct Credential {
    pub value: Value,
    /// The member as one text: the same for every member with the same
    /// login, however it was laid out.
    pub text: String,
    pub kind: Kind,
}
fn text(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control))
}
impl Credential {
    /// `value` as pi reads a login: an OAuth one has its access token, its
    /// refresh token and when the access token ends; a key one has a key or
    /// values for the environment, or both. Anything else is no login.
    pub fn parse(value: Value) -> Option<Self> {
        let kind = match value["type"].as_str()? {
            "oauth"
                if value["access"].is_string()
                    && value["refresh"].is_string()
                    && value["expires"].is_number() =>
            {
                Kind::Oauth
            }
            "api_key" => {
                let key = value.get("key");
                let env = value.get("env");
                let env_ok = env.is_none_or(|env| {
                    env.as_object()
                        .is_some_and(|env| env.values().all(Value::is_string))
                });
                if !key.is_none_or(Value::is_string) || !env_ok || (key.is_none() && env.is_none())
                {
                    return None;
                }
                Kind::ApiKey
            }
            _ => return None,
        };
        Some(Self {
            text: value.to_string(),
            value,
            kind,
        })
    }
    /// When the access token of an OAuth login ends, in Unix milliseconds.
    pub fn expires(&self) -> Option<i64> {
        let expires = &self.value["expires"];
        expires
            .as_i64()
            .or_else(|| expires.as_f64().map(|at| at as i64))
    }
    fn access(&self) -> Option<&str> {
        self.value["access"].as_str().filter(|s| !s.is_empty())
    }
    /// The key of a key login, as it is written: pi may still read a
    /// variable or run a command for it.
    pub fn key(&self) -> Option<&str> {
        match self.kind {
            Kind::ApiKey => self.value["key"].as_str(),
            Kind::Oauth => None,
        }
    }
}

/// Whose a login is: a key every login of the account gives, and what is
/// shown of the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Who {
    pub key: String,
    pub email: Option<String>,
    pub plan: Option<String>,
}
fn digest(parts: Value) -> String {
    storage::digest(parts.to_string().as_bytes())
}
/// Whose the login `credential` of `provider` is, told without asking
/// anyone; `None` where nothing in it tells.
pub(crate) fn local(provider: &str, credential: &Credential) -> Option<Who> {
    let plain = |key: String| Who {
        key,
        email: None,
        plan: None,
    };
    let value = &credential.value;
    if credential.kind == Kind::ApiKey {
        // A key is the account. Values for the environment alone tell
        // nothing apart: there is one such login for a provider.
        return Some(plain(match credential.key() {
            Some(key) if !key.is_empty() => digest(json!(["key", key])),
            _ => digest(json!(["env", provider])),
        }));
    }
    let refresh = value["refresh"].as_str().filter(|s| !s.is_empty());
    match provider {
        "openai-codex" | "openai" => chatgpt(credential),
        // The GitHub token, which a renewal of the Copilot token keeps.
        "github-copilot" => refresh.map(|refresh| {
            plain(digest(json!([
                "github",
                refresh,
                value["enterpriseUrl"].as_str().unwrap_or_default()
            ])))
        }),
        // A key that never needs renewing, handed out at sign-in.
        "openrouter" => credential
            .access()
            .map(|access| plain(digest(json!(["openrouter", access])))),
        // Told by Anthropic or Google alone: their tokens tell nothing. A
        // Google refresh token tells the sign-in, not the account.
        "anthropic" | GOOGLE => None,
        _ => jwt(credential),
    }
}
/// What one sign-in of `provider` keeps through every renewal, where that
/// is all the login itself tells: Google renews the access token of a
/// sign-in and never its refresh token, and each `/login` hands out another.
pub(crate) fn sign_in<'a>(provider: &str, credential: &'a Credential) -> Option<&'a str> {
    if provider != GOOGLE || credential.kind != Kind::Oauth {
        return None;
    }
    credential.value["refresh"]
        .as_str()
        .filter(|s| !s.is_empty())
}
/// The key a login goes by while Google has not told whose it is: its
/// sign-in, which is all every Google AI Ultra login went by before Google
/// was asked.
pub(crate) fn sign_in_key(provider: &str, credential: &Credential) -> Option<String> {
    sign_in(provider, credential).map(|refresh| digest(json!(["google", refresh])))
}
/// The key of the Google account `subject` is, whatever it signs in to.
pub(crate) fn google_key(subject: &str) -> String {
    digest(json!(["google", subject]))
}
/// Whether the account holding `credential` as `identity` still waits for
/// Google to tell whose it is: it goes by its sign-in, or by nothing.
pub(crate) fn unconfirmed(provider: &str, identity: Option<&str>, credential: &Credential) -> bool {
    sign_in_key(provider, credential).is_some_and(|key| identity.is_none_or(|id| id == key))
}
/// A ChatGPT login, told the way Vela tells a Codex account.
fn chatgpt(credential: &Credential) -> Option<Who> {
    let claims = core::claims(credential.access()?)?;
    let workspace = credential.value["accountId"].as_str();
    let identity = core::chatgpt_identity(&[&claims], workspace).ok()?;
    let email = text(&claims["https://api.openai.com/profile"]["email"])
        .or_else(|| text(&claims["email"]))
        .map(str::to_owned);
    let plan = text(&claims["https://api.openai.com/auth"]["chatgpt_plan_type"])
        .filter(|plan| plan.len() <= 64)
        .map(|plan| core::plan_label(plan).to_owned());
    Some(Who {
        key: identity.identity,
        email,
        plan,
    })
}
/// A login whose access token is a JWT: its issuer and subject.
fn jwt(credential: &Credential) -> Option<Who> {
    let claims = core::claims(credential.access()?)?;
    let (issuer, subject) = (text(&claims["iss"])?, text(&claims["sub"])?);
    Some(Who {
        key: digest(json!(["jwt", issuer, subject])),
        email: text(&claims["email"]).map(str::to_owned),
        plan: None,
    })
}

/// An Anthropic account as its profile tells it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Profile {
    pub account: String,
    pub organization: Option<String>,
    pub email: Option<String>,
    pub plan: Option<String>,
}
impl Profile {
    pub fn who(self) -> Who {
        Who {
            // The key Vela's Claude Code accounts go by, so that one account
            // is one key wherever it is signed in.
            key: account_key(&self.account, self.organization.as_deref()),
            email: self.email,
            plan: self.plan,
        }
    }
}
/// A Google account as its userinfo tells it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GoogleAccount {
    /// What Google keeps for the account, whatever it signs in to.
    pub subject: String,
    pub email: Option<String>,
}
impl GoogleAccount {
    pub fn who(self) -> Who {
        Who {
            key: google_key(&self.subject),
            email: self.email,
            plan: None,
        }
    }
}
/// Who a subscription login is, asked of its provider.
pub(crate) trait Profiles: Send + Sync {
    /// The profile of the Anthropic account whose access token is `token`;
    /// `None` where it cannot be had.
    fn anthropic(&self, token: &str) -> Option<Profile>;
    /// The Google account whose access token is `token`; `None` where it
    /// cannot be had.
    fn google(&self, token: &str) -> Option<GoogleAccount>;
}
/// Where Anthropic tells an OAuth login its account, as Claude Code asks it.
pub(crate) const PROFILE_ENDPOINT: &str = "https://api.anthropic.com/api/oauth/profile";
/// Where Google tells the holder of an access token its account.
pub(crate) const USERINFO_ENDPOINT: &str = "https://openidconnect.googleapis.com/v1/userinfo";
/// Asks Anthropic or Google itself. The token is used as it is and never
/// renewed.
pub(crate) struct Official {
    anthropic: String,
    google: String,
}
impl Default for Official {
    fn default() -> Self {
        Self {
            anthropic: PROFILE_ENDPOINT.to_owned(),
            google: USERINFO_ENDPOINT.to_owned(),
        }
    }
}
impl Official {
    #[cfg(test)]
    pub fn at(endpoint: &str) -> Self {
        Self {
            anthropic: endpoint.to_owned(),
            google: endpoint.to_owned(),
        }
    }
    /// What `endpoint` answers a GET with `token` and `headers`; `None` for
    /// a failure or an answer that is no JSON. Asked from a thread that may
    /// block, as everything that reads pi's logins runs on one: the runtime
    /// answers it meanwhile.
    fn get(&self, endpoint: &str, token: &str, headers: &[(&str, &str)]) -> Option<Value> {
        let handle = tokio::runtime::Handle::try_current().ok()?;
        // A runtime on this thread alone could not answer while it waits.
        if handle.runtime_flavor() != tokio::runtime::RuntimeFlavor::MultiThread {
            return None;
        }
        let client = crate::download::direct_client(10, Some(10), "").ok()?;
        handle.block_on(async {
            let mut request = client.get(endpoint).bearer_auth(token);
            for (name, value) in headers {
                request = request.header(*name, *value);
            }
            let response = request.send().await.ok()?;
            if !response.status().is_success() {
                return None;
            }
            response.json::<Value>().await.ok()
        })
    }
}
impl Profiles for Official {
    fn anthropic(&self, token: &str) -> Option<Profile> {
        let beta = [("anthropic-beta", "oauth-2025-04-20")];
        profile(&self.get(&self.anthropic, token, &beta)?)
    }
    fn google(&self, token: &str) -> Option<GoogleAccount> {
        userinfo(&self.get(&self.google, token, &[])?)
    }
}
/// What a userinfo answer tells: the account's subject and its address.
pub(crate) fn userinfo(answer: &Value) -> Option<GoogleAccount> {
    Some(GoogleAccount {
        subject: text(&answer["sub"])?.to_owned(),
        email: text(&answer["email"]).map(str::to_owned),
    })
}
/// What a profile answer tells: the account, its organization, its address
/// and its plan, named as Claude Code names it.
pub(crate) fn profile(answer: &Value) -> Option<Profile> {
    let (account, organization) = (&answer["account"], &answer["organization"]);
    let tier = text(&organization["rate_limit_tier"]).unwrap_or_default();
    let plan = if tier.contains("max_20x") {
        Some("Max 20x")
    } else if tier.contains("max_5x") {
        Some("Max 5x")
    } else {
        match text(&organization["organization_type"]) {
            Some("claude_max") => Some("Max"),
            Some("claude_pro") => Some("Pro"),
            Some("claude_team") => Some("Team"),
            Some("claude_enterprise") => Some("Enterprise"),
            _ if account["has_claude_max"] == true => Some("Max"),
            _ if account["has_claude_pro"] == true => Some("Pro"),
            _ => None,
        }
    };
    Some(Profile {
        account: text(&account["uuid"])?.to_owned(),
        organization: text(&organization["uuid"]).map(str::to_owned),
        email: text(&account["email"])
            .or_else(|| text(&account["email_address"]))
            .map(str::to_owned),
        plan: plan.map(str::to_owned),
    })
}
/// Whether the login `credential` of `provider` is one whose account is
/// asked of its provider: an Anthropic or a Google AI Ultra subscription.
fn asked_of_provider(provider: &str, credential: &Credential) -> bool {
    matches!(provider, "anthropic" | GOOGLE) && credential.kind == Kind::Oauth
}
/// Whether `identify` asks the provider of the login `credential` whose it
/// is at `now`: only while its access token has not ended.
pub(crate) fn asks(provider: &str, credential: &Credential, now: i64) -> bool {
    asked_of_provider(provider, credential)
        && credential.expires().is_some_and(|at| at > now)
        && credential.access().is_some()
}
/// Whose the login `credential` of `provider` is. An Anthropic or a Google
/// AI Ultra subscription login is asked of Anthropic or Google while its
/// access token has not ended.
pub(crate) fn identify(
    provider: &str,
    credential: &Credential,
    profiles: &dyn Profiles,
    now: i64,
) -> Option<Who> {
    if !asked_of_provider(provider, credential) {
        return local(provider, credential);
    }
    if !asks(provider, credential, now) {
        return None;
    }
    let token = credential.access()?;
    match provider {
        GOOGLE => profiles.google(token).map(GoogleAccount::who),
        _ => profiles.anthropic(token).map(Profile::who),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};

    fn jwt_of(claims: Value) -> String {
        format!("e30.{}.fixture", URL_SAFE_NO_PAD.encode(claims.to_string()))
    }
    fn oauth(provider_fields: Value) -> Credential {
        let mut value = json!({"type": "oauth", "access": "fixture-access", "refresh": "fixture-refresh", "expires": 4_102_444_800_000_i64});
        value
            .as_object_mut()
            .unwrap()
            .extend(provider_fields.as_object().unwrap().clone());
        Credential::parse(value).unwrap()
    }
    struct NoProfiles;
    impl Profiles for NoProfiles {
        fn anthropic(&self, _: &str) -> Option<Profile> {
            panic!("asked Anthropic")
        }
        fn google(&self, _: &str) -> Option<GoogleAccount> {
            panic!("asked Google")
        }
    }

    #[test]
    fn only_what_pi_takes_for_a_login_is_one() {
        assert!(Credential::parse(
            json!({"type": "oauth", "access": "a", "refresh": "r", "expires": 1})
        )
        .is_some());
        assert!(
            Credential::parse(json!({"type": "oauth", "access": "a", "refresh": "r"})).is_none()
        );
        assert!(Credential::parse(
            json!({"type": "oauth", "access": 1, "refresh": "r", "expires": 1})
        )
        .is_none());
        assert!(Credential::parse(json!({"type": "api_key", "key": "k"})).is_some());
        assert!(Credential::parse(json!({"type": "api_key", "env": {"A": "b"}})).is_some());
        assert!(Credential::parse(json!({"type": "api_key", "env": {"A": 1}})).is_none());
        assert!(Credential::parse(json!({"type": "api_key"})).is_none());
        assert!(Credential::parse(json!({"type": "fixture"})).is_none());
        assert!(Credential::parse(json!("fixture")).is_none());
        // The same login however it was laid out.
        let one =
            Credential::parse(serde_json::from_str(r#"{"type":"api_key","key":"k"}"#).unwrap());
        let other = Credential::parse(
            serde_json::from_str("{\n  \"key\": \"k\",\n  \"type\": \"api_key\"\n}").unwrap(),
        );
        assert_eq!(one.unwrap().text, other.unwrap().text);
    }

    #[test]
    fn each_provider_is_told_by_what_outlives_its_renewals() {
        let none = NoProfiles;
        let who =
            |provider: &str, credential: &Credential| identify(provider, credential, &none, 0);
        // ChatGPT: the user and the workspace of the access token.
        let token = |user: &str, plan: &str| {
            jwt_of(json!({
                "sub": format!("auth0|{user}"),
                "https://api.openai.com/auth": {"chatgpt_user_id": user, "chatgpt_account_id": "fixture-workspace", "chatgpt_plan_type": plan},
                "https://api.openai.com/profile": {"email": format!("{user}@example.invalid")},
            }))
        };
        let first =
            oauth(json!({"access": token("alice", "plus"), "accountId": "fixture-workspace"}));
        let renewed = oauth(
            json!({"access": token("alice", "pro"), "refresh": "other", "accountId": "fixture-workspace"}),
        );
        let other = oauth(json!({"access": token("bob", "plus")}));
        let alice = who("openai-codex", &first).unwrap();
        assert_eq!(alice.email.as_deref(), Some("alice@example.invalid"));
        assert_eq!(alice.plan.as_deref(), Some("Plus"));
        assert_eq!(who("openai-codex", &renewed).unwrap().key, alice.key);
        assert_ne!(who("openai", &other).unwrap().key, alice.key);
        // A token that is no JWT tells nothing.
        assert_eq!(who("openai-codex", &oauth(json!({}))), None);
        // Copilot: the GitHub token; OpenRouter: the key it handed out.
        let copilot = |access: &str, refresh: &str| {
            who(
                "github-copilot",
                &oauth(json!({"access": access, "refresh": refresh})),
            )
            .unwrap()
            .key
        };
        assert_eq!(copilot("tid=1", "gho_a"), copilot("tid=2", "gho_a"));
        assert_ne!(copilot("tid=1", "gho_a"), copilot("tid=1", "gho_b"));
        // Google: nothing without asking; the refresh token is the sign-in,
        // which no other provider has, keyed as every Google login was
        // before Google was asked.
        let google = |access: &str, refresh: &str| {
            oauth(json!({"access": access, "refresh": refresh, "expires": 0}))
        };
        assert_eq!(who(GOOGLE, &google("ya29.a", "1//a")), None);
        assert_eq!(local(GOOGLE, &google("ya29.a", "1//a")), None);
        assert_eq!(sign_in(GOOGLE, &google("ya29.a", "1//a")), Some("1//a"));
        assert_eq!(
            sign_in_key(GOOGLE, &google("ya29.a", "1//a")),
            Some(storage::digest(br#"["google","1//a"]"#))
        );
        assert_eq!(
            sign_in_key(GOOGLE, &google("ya29.a", "1//a")),
            sign_in_key(GOOGLE, &google("ya29.b", "1//a"))
        );
        assert_ne!(
            sign_in_key(GOOGLE, &google("ya29.a", "1//a")),
            sign_in_key(GOOGLE, &google("ya29.a", "1//b"))
        );
        assert_eq!(sign_in("github-copilot", &google("tid", "gho_a")), None);
        assert_eq!(sign_in(GOOGLE, &google("ya29.a", "")), None);
        let openrouter = |access: &str| {
            who(
                "openrouter",
                &oauth(json!({"access": access, "refresh": ""})),
            )
            .unwrap()
            .key
        };
        assert_ne!(openrouter("sk-or-a"), openrouter("sk-or-b"));
        // A key, whatever the provider; values for the environment alone are
        // one login for the provider.
        let key = |provider: &str, value: Value| {
            who(provider, &Credential::parse(value).unwrap())
                .unwrap()
                .key
        };
        assert_eq!(
            key("anthropic", json!({"type": "api_key", "key": "k1"})),
            key(
                "anthropic",
                json!({"type": "api_key", "key": "k1", "env": {"A": "b"}})
            )
        );
        assert_ne!(
            key("anthropic", json!({"type": "api_key", "key": "k1"})),
            key("anthropic", json!({"type": "api_key", "key": "k2"}))
        );
        assert_eq!(
            key("azure", json!({"type": "api_key", "env": {"A": "1"}})),
            key("azure", json!({"type": "api_key", "env": {"A": "2"}}))
        );
        assert_ne!(
            key("azure", json!({"type": "api_key", "env": {"A": "1"}})),
            key(
                "google-vertex",
                json!({"type": "api_key", "env": {"A": "1"}})
            )
        );
        // Any other: the issuer and subject of a JWT, or nothing.
        let xai = |sub: &str| {
            who(
                "xai",
                &oauth(
                    json!({"access": jwt_of(json!({"iss": "https://auth.x.example.invalid", "sub": sub, "email": "x@example.invalid"}))}),
                ),
            )
        };
        assert_eq!(xai("u1").unwrap().key, xai("u1").unwrap().key);
        assert_ne!(xai("u1").unwrap().key, xai("u2").unwrap().key);
        assert_eq!(
            xai("u1").unwrap().email.as_deref(),
            Some("x@example.invalid")
        );
        for provider in ["xai", "kimi-coding", "meta", "radius", "fixture-extension"] {
            assert_eq!(
                who(provider, &oauth(json!({"access": "opaque"}))),
                None,
                "{provider}"
            );
        }
    }

    #[test]
    fn an_anthropic_subscription_is_asked_of_anthropic_while_its_token_lasts() {
        struct Answer(std::sync::atomic::AtomicUsize);
        impl Profiles for Answer {
            fn anthropic(&self, token: &str) -> Option<Profile> {
                self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                (token == "fixture-access").then(|| Profile {
                    account: "fixture-account".into(),
                    organization: Some("fixture-org".into()),
                    email: Some("a@example.invalid".into()),
                    plan: Some("Max".into()),
                })
            }
            fn google(&self, _: &str) -> Option<GoogleAccount> {
                panic!("asked Google")
            }
        }
        let asked = Answer(Default::default());
        let login = oauth(json!({"expires": 2_000}));
        let who = identify("anthropic", &login, &asked, 1_000).unwrap();
        assert_eq!(who.key, account_key("fixture-account", Some("fixture-org")));
        assert_eq!(who.email.as_deref(), Some("a@example.invalid"));
        // Not once its access token has ended.
        assert_eq!(identify("anthropic", &login, &asked, 2_000), None);
        assert_eq!(asked.0.load(std::sync::atomic::Ordering::SeqCst), 1);
        // A key login of Anthropic is its key.
        let key = Credential::parse(json!({"type": "api_key", "key": "sk-ant-fixture"})).unwrap();
        assert!(identify("anthropic", &key, &NoProfiles, 0).is_some());
    }

    #[test]
    fn a_google_subscription_is_asked_of_google_while_its_token_lasts() {
        struct Answer(std::sync::atomic::AtomicUsize);
        impl Profiles for Answer {
            fn anthropic(&self, _: &str) -> Option<Profile> {
                panic!("asked Anthropic")
            }
            fn google(&self, token: &str) -> Option<GoogleAccount> {
                self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                (token == "fixture-access").then(|| GoogleAccount {
                    subject: "fixture-subject".into(),
                    email: Some("g@example.invalid".into()),
                })
            }
        }
        let asked = Answer(Default::default());
        let login = oauth(json!({"refresh": "1//fixture", "expires": 2_000}));
        let who = identify(GOOGLE, &login, &asked, 1_000).unwrap();
        assert_eq!(who.key, google_key("fixture-subject"));
        assert_eq!(who.email.as_deref(), Some("g@example.invalid"));
        assert_eq!(who.plan, None);
        assert!(asks(GOOGLE, &login, 1_000));
        // Not once its access token has ended; a failure tells nothing.
        assert!(!asks(GOOGLE, &login, 2_000));
        assert_eq!(identify(GOOGLE, &login, &asked, 2_000), None);
        let other = oauth(json!({"access": "fixture-other", "expires": 2_000}));
        assert_eq!(identify(GOOGLE, &other, &asked, 1_000), None);
        assert_eq!(asked.0.load(std::sync::atomic::Ordering::SeqCst), 2);
        // The sign-in waits for Google until an account holds what it told.
        let by_sign_in = sign_in_key(GOOGLE, &login).unwrap();
        assert!(unconfirmed(GOOGLE, None, &login));
        assert!(unconfirmed(GOOGLE, Some(&by_sign_in), &login));
        assert!(!unconfirmed(GOOGLE, Some(&who.key), &login));
        assert!(!unconfirmed("github-copilot", None, &login));
        // A key login of the provider is its key, and nobody is asked.
        let key = Credential::parse(json!({"type": "api_key", "key": "fixture-key"})).unwrap();
        assert!(!asks(GOOGLE, &key, 0));
        assert!(identify(GOOGLE, &key, &NoProfiles, 0).is_some());
        assert_eq!(sign_in(GOOGLE, &key), None);
    }

    #[test]
    fn userinfo_tells_the_subject_and_the_address() {
        let answer = json!({"sub": "1234567890", "email": "g@example.invalid", "email_verified": true, "picture": "https://example.invalid/p"});
        assert_eq!(
            userinfo(&answer),
            Some(GoogleAccount {
                subject: "1234567890".into(),
                email: Some("g@example.invalid".into()),
            })
        );
        assert_eq!(userinfo(&json!({"sub": "1234567890"})).unwrap().email, None);
        assert_eq!(userinfo(&json!({"email": "g@example.invalid"})), None);
        assert_eq!(userinfo(&json!({"sub": ""})), None);
        assert_eq!(userinfo(&json!([])), None);
    }

    #[test]
    fn a_profile_names_the_account_its_organization_and_its_plan() {
        let answer = json!({
            "account": {"uuid": "fixture-account", "email": "a@example.invalid", "has_claude_max": true},
            "organization": {"uuid": "fixture-org", "organization_type": "claude_max", "rate_limit_tier": "default_claude_max_20x"},
        });
        let read = profile(&answer).unwrap();
        assert_eq!(read.account, "fixture-account");
        assert_eq!(read.organization.as_deref(), Some("fixture-org"));
        assert_eq!(read.email.as_deref(), Some("a@example.invalid"));
        assert_eq!(read.plan.as_deref(), Some("Max 20x"));
        let pro = json!({"account": {"uuid": "u", "has_claude_pro": true}, "organization": {}});
        assert_eq!(profile(&pro).unwrap().plan.as_deref(), Some("Pro"));
        assert_eq!(profile(&json!({"account": {}})), None);
        assert_eq!(profile(&json!([])), None);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn anthropic_is_asked_once_with_the_token_as_it_is_and_a_failure_tells_nothing() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!(
            "http://{}/api/oauth/profile",
            listener.local_addr().unwrap()
        );
        let (seen, mut heard) = tokio::sync::mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            for n in 0..3 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = vec![0; 8192];
                let count = stream.read(&mut bytes).await.unwrap();
                let _ = seen.send(String::from_utf8_lossy(&bytes[..count]).into_owned());
                let (status, body) = match n {
                    0 => ("200 OK", json!({"account": {"uuid": "fixture-account", "email": "a@example.invalid"}, "organization": {"uuid": "fixture-org", "organization_type": "claude_pro"}}).to_string()),
                    1 => ("401 Unauthorized", "{}".to_owned()),
                    _ => ("200 OK", "not json".to_owned()),
                };
                let reply = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                stream.write_all(reply.as_bytes()).await.unwrap();
            }
        });
        let official = Official::at(&endpoint);
        let answers = tokio::task::spawn_blocking(move || {
            (0..3)
                .map(|_| official.anthropic("sk-ant-oat-fixture"))
                .collect::<Vec<_>>()
        })
        .await
        .unwrap();
        assert_eq!(
            answers[0],
            Some(Profile {
                account: "fixture-account".into(),
                organization: Some("fixture-org".into()),
                email: Some("a@example.invalid".into()),
                plan: Some("Pro".into()),
            })
        );
        assert_eq!(answers[1], None);
        assert_eq!(answers[2], None);
        let request = heard.recv().await.unwrap();
        assert!(request.starts_with("GET /api/oauth/profile "), "{request}");
        assert!(request.contains("authorization: Bearer sk-ant-oat-fixture"));
        assert!(request.contains("anthropic-beta: oauth-2025-04-20"));
        for _ in 0..2 {
            heard.recv().await.unwrap();
        }
        // Nothing is asked where no runtime could answer meanwhile.
        let elsewhere = Official::at(&endpoint);
        let unasked = std::thread::spawn(move || elsewhere.anthropic("fixture"));
        assert_eq!(unasked.join().unwrap(), None);
        assert!(heard.try_recv().is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn google_is_asked_at_userinfo_with_the_token_as_it_is_and_a_failure_tells_nothing() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1/userinfo", listener.local_addr().unwrap());
        let (seen, mut heard) = tokio::sync::mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            for n in 0..3 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = vec![0; 8192];
                let count = stream.read(&mut bytes).await.unwrap();
                let _ = seen.send(String::from_utf8_lossy(&bytes[..count]).into_owned());
                let (status, body) = match n {
                    0 => ("200 OK", json!({"sub": "fixture-subject", "email": "g@example.invalid", "name": "Fixture"}).to_string()),
                    1 => ("401 Unauthorized", json!({"error": "invalid_token"}).to_string()),
                    _ => ("200 OK", json!({"email": "g@example.invalid"}).to_string()),
                };
                let reply = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                stream.write_all(reply.as_bytes()).await.unwrap();
            }
        });
        let official = Official::at(&endpoint);
        let answers = tokio::task::spawn_blocking(move || {
            (0..3)
                .map(|_| official.google("ya29.fixture"))
                .collect::<Vec<_>>()
        })
        .await
        .unwrap();
        assert_eq!(
            answers[0],
            Some(GoogleAccount {
                subject: "fixture-subject".into(),
                email: Some("g@example.invalid".into()),
            })
        );
        assert_eq!(answers[1], None);
        assert_eq!(answers[2], None);
        // The access token as pi holds it, and nothing else of the login.
        let request = heard.recv().await.unwrap().to_ascii_lowercase();
        assert!(request.starts_with("get /v1/userinfo "), "{request}");
        assert!(request.contains("authorization: bearer ya29.fixture"));
        assert!(!request.contains("dpop") && !request.contains("anthropic-beta"));
        for _ in 0..2 {
            heard.recv().await.unwrap();
        }
        assert_eq!(
            Official::default().google,
            "https://openidconnect.googleapis.com/v1/userinfo"
        );
    }

    #[test]
    fn providers_are_named_as_pi_names_them_and_listed_subscriptions_first() {
        assert_eq!(label("anthropic"), "Anthropic");
        assert_eq!(label("openai-codex"), "OpenAI Codex");
        assert_eq!(label("fixture-extension"), "fixture-extension");
        let mut providers = vec!["fixture-extension", "deepseek", "openrouter", "anthropic"];
        providers.sort_by_key(|p| rank(p));
        assert_eq!(
            providers,
            ["anthropic", "openrouter", "deepseek", "fixture-extension"]
        );
        assert!(quota("anthropic") && quota("openai-codex") && !quota("xai"));
    }
}
