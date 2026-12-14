//! pi's logins asked for their quotas, of a fake in place of ChatGPT and
//! Claude.
use super::*;
use crate::usage::{
    model::{Attempt, Record, Tokens},
    Remaining,
};
use rust_decimal::Decimal;
use serde_json::json;
use std::fs;

/// Answers in place of ChatGPT and Claude, and tells what it was asked.
#[derive(Default)]
struct Fake {
    claude: Mutex<Vec<std::result::Result<Vec<Window>, &'static str>>>,
    /// From when Claude says it may be asked again, with whatever it does
    /// not answer.
    retry_at: Option<i64>,
    chatgpt: Option<&'static str>,
    asked: Mutex<Vec<String>>,
}
impl Ask for Fake {
    async fn chatgpt(&self, login: &QuotaLogin) -> Result<codex_quota::Quota> {
        self.asked.lock().push(format!(
            "chatgpt:{}:{}",
            login.access_token, login.workspace
        ));
        match self.chatgpt {
            Some(message) => Err(failure(message)),
            None => Ok(codex_quota::Quota {
                plan: Some("Plus".into()),
                periods: vec![Remaining {
                    label: "5H".into(),
                    percent: 62.0,
                    remaining: Decimal::from(62),
                    window: Some((now() - 3_600_000, now() + 3_600_000)),
                }],
            }),
        }
    }
    async fn claude(
        &self,
        token: &str,
    ) -> std::result::Result<claude_quota::Answer, claude_quota::Unanswered> {
        self.asked.lock().push(format!("claude:{token}"));
        match self.claude.lock().remove(0) {
            Ok(windows) => Ok(claude_quota::Answer {
                windows,
                extra: None,
                breakdown: Vec::new(),
            }),
            Err(message) => Err(claude_quota::Unanswered {
                error: failure(message),
                retry_at: self.retry_at,
            }),
        }
    }
}

const HOUR: i64 = 3_600_000;
fn window(id: &str, used: i64, starts: i64, ends: i64) -> Window {
    Window {
        id: id.into(),
        label: id.into(),
        used_percent: used as f64,
        used_decimal: Decimal::from(used),
        resets_at: Some(ends),
        starts_at: Some(starts),
        ..Window::default()
    }
}
fn windows(week_used: i64) -> Vec<Window> {
    windows_at(now(), week_used)
}
/// The periods Claude tells of as read at `at`. Two reads of the same
/// periods are built of one `at`: Claude tells their ends the same from one
/// read to the next.
fn windows_at(at: i64, week_used: i64) -> Vec<Window> {
    vec![
        window("five_hour", 20, at - HOUR, at + 4 * HOUR),
        window("seven_day", week_used, at - 48 * HOUR, at + 120 * HOUR),
    ]
}

/// A data directory with pi's agent directory in it, the logins `auth` in
/// pi's `auth.json` and the accounts `prefix-a` and `prefix-c` saved of the
/// Anthropic and ChatGPT ones, holding them.
fn setup(prefix: &str, auth: Value) -> (tempfile::TempDir, super::super::Service) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("agent");
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join("auth.json"), auth.to_string()).unwrap();
    let saved = |id: String, provider: &str, name: &str| {
        json!({
            "id": id,
            "provider": provider,
            "name": name,
            "credential": Credential::parse(auth[provider].clone()).unwrap().text,
            "updatedAt": 0,
        })
    };
    fs::write(
        dir.path().join("pi-accounts.json"),
        json!({
            "entries": [
                saved(format!("{prefix}-a"), "anthropic", "工作账号"),
                saved(format!("{prefix}-c"), "openai-codex", "团队账号"),
            ],
            // As `crate::pi_auth` keeps it.
            "schema": 1,
            "providers": {
                "anthropic": {"active": format!("{prefix}-a")},
                "openai-codex": {"active": format!("{prefix}-c")},
            },
        })
        .to_string(),
    )
    .unwrap();
    let usage = super::super::Service::new(dir.path());
    (dir, usage)
}
fn logins(expires: i64) -> Value {
    json!({
        "openrouter": {"type": "api_key", "key": "fixture-key"},
        "openai-codex": {"type": "oauth", "access": "fixture-codex-token", "refresh": "fixture", "expires": expires, "accountId": "fixture-workspace"},
        "anthropic": {"type": "oauth", "access": "fixture-anthropic-token", "refresh": "fixture", "expires": expires},
    })
}
fn asked(refresh: bool) -> Asked<'static> {
    Asked {
        refresh,
        asking: true,
        only: None,
        quota_only: false,
    }
}
async fn ask(
    fake: &Fake,
    dir: &tempfile::TempDir,
    usage: &super::super::Service,
    asked: Asked<'_>,
) -> (Vec<PiQuotaAccount>, Option<bool>) {
    quotas(fake, usage, &dir.path().join("agent"), dir.path(), asked).await
}

#[tokio::test]
async fn each_login_is_asked_of_its_provider_with_the_token_pi_holds() {
    let (dir, usage) = setup("dispatch", logins(now() + HOUR));
    let fake = Fake {
        claude: Mutex::new(vec![Ok(windows(40))]),
        ..Fake::default()
    };
    let (accounts, changed) = ask(&fake, &dir, &usage, asked(true)).await;
    assert_eq!(changed, Some(true));
    assert_eq!(
        *fake.asked.lock(),
        [
            "claude:fixture-anthropic-token",
            "chatgpt:fixture-codex-token:fixture-workspace"
        ]
    );
    let [claude, chatgpt, other] = &accounts[..] else {
        panic!("three logins, got {accounts:?}");
    };
    assert_eq!(
        (claude.account.id.as_str(), claude.account.name.as_deref()),
        ("dispatch-a", Some("工作账号"))
    );
    assert_eq!(claude.provider_label, "Anthropic (Claude Pro/Max)");
    let labels: Vec<_> = claude.account.tracks[0]
        .periods
        .iter()
        .map(|p| p.label.as_str())
        .collect();
    assert_eq!(labels, ["5H", "7D"]);
    assert!(claude.account.current && claude.account.refreshed_at.is_some());
    assert_eq!(chatgpt.account.plan.as_deref(), Some("Plus"));
    assert_eq!(chatgpt.account.tracks[0].periods.len(), 1);
    assert_eq!(other.provider, "openrouter");
    assert_eq!(other.account.note.as_deref(), Some(NO_QUOTA));
    assert!(other.account.tracks.is_empty());

    // What was read is held five minutes for whoever does not ask anew.
    let (again, changed) = ask(&fake, &dir, &usage, asked(false)).await;
    assert_eq!(changed, None);
    assert_eq!(fake.asked.lock().len(), 2);
    assert_eq!(again, accounts);

    // The tray lists the logins with a quota, under their provider's name.
    let tray = Asked {
        quota_only: true,
        asking: false,
        ..asked(false)
    };
    let (listed, _) = ask(&fake, &dir, &usage, tray).await;
    let names: Vec<_> = listed
        .into_iter()
        .map(|a| tray_named(a).name.unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "Anthropic (Claude Pro/Max) · 工作账号",
            "ChatGPT Plus/Pro (Codex) · 团队账号"
        ]
    );
    // One account alone.
    let one = Asked {
        only: Some("dispatch-c"),
        ..asked(false)
    };
    let (alone, _) = ask(&fake, &dir, &usage, one).await;
    assert_eq!(alone.len(), 1);
    assert_eq!(alone[0].provider, "openai-codex");
}

#[tokio::test]
async fn a_token_past_its_end_waits_for_pi_to_renew_it() {
    let (dir, usage) = setup("expired", logins(now() - HOUR));
    let fake = Fake::default();
    let (accounts, _) = ask(&fake, &dir, &usage, asked(true)).await;
    assert!(fake.asked.lock().is_empty());
    for account in &accounts[..2] {
        assert_eq!(account.account.note.as_deref(), Some(AWAITING));
        assert!(!account.account.expired);
    }
}

#[tokio::test]
async fn a_login_no_longer_taken_is_for_pi_to_sign_in_again() {
    let (dir, usage) = setup("revoked", logins(now() + HOUR));
    let fake = Fake {
        claude: Mutex::new(vec![Err(claude_quota::REVOKED)]),
        chatgpt: Some(codex_quota::OVER),
        ..Fake::default()
    };
    let (accounts, _) = ask(&fake, &dir, &usage, asked(true)).await;
    for account in &accounts[..2] {
        assert_eq!(account.account.note.as_deref(), Some(REVOKED));
        assert!(account.account.expired);
    }
}

#[tokio::test]
async fn a_login_claude_was_asked_of_too_often_is_not_asked_again_before_it_may_be() {
    const LIMITED: &str = "Claude 额度查询受限，请稍后重试";
    let of_claude = |fake: &Fake| {
        let asked = fake.asked.lock();
        asked.iter().filter(|a| a.starts_with("claude:")).count()
    };
    let (dir, usage) = setup("limited", logins(now() + HOUR));
    let fake = Fake {
        claude: Mutex::new(vec![Err(LIMITED), Ok(windows(40))]),
        retry_at: Some(now() + HOUR),
        ..Fake::default()
    };
    let (first, _) = ask(&fake, &dir, &usage, asked(true)).await;
    assert_eq!(first[0].account.note.as_deref(), Some(LIMITED));
    // Whoever asks anew before then is told what was read: Claude is left
    // alone until it said it may be asked.
    let (again, _) = ask(&fake, &dir, &usage, asked(true)).await;
    assert_eq!(of_claude(&fake), 1);
    assert_eq!(again[0], first[0]);

    // Once that time is past, asking anew asks Claude.
    let (dir, usage) = setup("limited-before", logins(now() + HOUR));
    let fake = Fake {
        claude: Mutex::new(vec![Err(LIMITED), Ok(windows(40))]),
        retry_at: Some(now() - 1),
        ..Fake::default()
    };
    ask(&fake, &dir, &usage, asked(true)).await;
    let (after, _) = ask(&fake, &dir, &usage, asked(true)).await;
    assert_eq!(of_claude(&fake), 2);
    assert_eq!(after[0].account.note, None);
    assert_eq!(after[0].account.tracks[0].periods.len(), 2);
}

#[tokio::test]
async fn a_period_reset_ahead_of_its_time_is_told_and_kept() {
    let (dir, usage) = setup("reset", logins(now() + HOUR));
    let at = now();
    let fake = Fake {
        claude: Mutex::new(vec![
            Ok(windows_at(at, 60)),
            Ok(windows_at(at, 5)),
            Err("Claude 额度查询失败，请重试"),
        ]),
        ..Fake::default()
    };
    let week = |accounts: &[PiQuotaAccount]| accounts[0].account.tracks[0].periods[1].clone();
    let (first, _) = ask(&fake, &dir, &usage, asked(true)).await;
    assert_eq!(week(&first).restarted_at, None);
    assert!(kept(&usage, "reset-a").is_some());
    std::thread::sleep(Duration::from_millis(5));
    let (second, changed) = ask(&fake, &dir, &usage, asked(true)).await;
    assert_eq!(changed, Some(true));
    let restarted = week(&second).restarted_at.expect("the week was reset");
    let Some(crate::tray_quota_rpc::TrayQuotaBounds::Range { start, .. }) = week(&second).bounds
    else {
        panic!("the week has its bounds");
    };
    assert_eq!(start, restarted);
    // A read that fails tells the periods kept, and why.
    let (third, _) = ask(&fake, &dir, &usage, asked(true)).await;
    assert_eq!(
        third[0].account.note.as_deref(),
        Some("Claude 额度查询失败，请重试")
    );
    assert_eq!(week(&third).restarted_at, Some(restarted));
}

#[tokio::test]
async fn a_login_no_saved_account_holds_yet_is_told_as_no_account_s() {
    let auth = logins(now() + HOUR);
    let (dir, usage) = setup("switched", auth.clone());
    let at = now();
    let fake = Fake {
        claude: Mutex::new(vec![Ok(windows_at(at, 60)), Ok(windows_at(at, 5))]),
        ..Fake::default()
    };
    let (first, _) = ask(&fake, &dir, &usage, asked(true)).await;
    assert_eq!(first[0].account.id, "switched-a");
    let (_, read_at) = kept(&usage, "switched-a").expect("kept for the account");
    // pi has taken another Anthropic login, which the accounts, still naming
    // the first one, have not yet.
    let mut other = auth;
    other["anthropic"]["access"] = json!("fixture-anthropic-other");
    other["anthropic"]["refresh"] = json!("fixture-other");
    fs::write(
        dir.path().join("agent").join("auth.json"),
        other.to_string(),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(5));
    let (second, _) = ask(&fake, &dir, &usage, asked(true)).await;
    assert_eq!(fake.asked.lock()[2], "claude:fixture-anthropic-other");
    let claude = &second[0].account;
    assert_eq!(
        (claude.id.as_str(), claude.name.as_deref()),
        ("pi:anthropic", Some(UNNAMED))
    );
    // Its periods are neither read against the first account's nor kept as
    // theirs, nor kept at all.
    assert_eq!(claude.tracks[0].periods[1].restarted_at, None);
    let (windows, at) = kept(&usage, "switched-a").unwrap();
    assert_eq!(at, read_at);
    let week = windows.iter().find(|w| w.id == "seven_day").unwrap();
    assert_eq!(week.used_percent, 60.0);
    assert!(kept(&usage, "pi:anthropic").is_none());
    // The ChatGPT login is still the one its account holds.
    assert_eq!(second[1].account.id, "switched-c");
}

#[tokio::test]
async fn a_renewed_login_is_still_its_account_s() {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("agent");
    fs::create_dir_all(&home).unwrap();
    let login = |n: u8| {
        let claims =
            json!({"iss": "https://issuer.example.invalid", "sub": "fixture-user", "n": n});
        json!({
            "type": "oauth",
            "access": format!("e30.{}.fixture", URL_SAFE_NO_PAD.encode(claims.to_string())),
            "refresh": format!("fixture-{n}"),
            "expires": now() + HOUR,
        })
    };
    let saved = Credential::parse(login(1)).unwrap();
    let who = crate::pi_auth::identity::local("xai", &saved).unwrap();
    fs::write(
        dir.path().join("pi-accounts.json"),
        json!({
            "entries": [{"id": "renewed-x", "provider": "xai", "name": "xAI 账号", "identity": who.key, "credential": saved.text, "updatedAt": 0}],
            "schema": 1,
            "providers": {"xai": {"active": "renewed-x"}},
        })
        .to_string(),
    )
    .unwrap();
    // pi has renewed the login since it was saved.
    fs::write(home.join("auth.json"), json!({"xai": login(2)}).to_string()).unwrap();
    let usage = super::super::Service::new(dir.path());
    let (accounts, _) = quotas(&Fake::default(), &usage, &home, dir.path(), asked(false)).await;
    assert_eq!(
        (
            accounts[0].account.id.as_str(),
            accounts[0].account.name.as_deref()
        ),
        ("renewed-x", Some("xAI 账号"))
    );
}

#[test]
fn an_account_carries_the_tray_fields_and_its_provider() {
    let account = PiQuotaAccount {
        account: TrayQuotaAccount {
            id: "a1".into(),
            name: Some("Anthropic · fixture".into()),
            current: true,
            ..TrayQuotaAccount::default()
        },
        provider: "anthropic".into(),
        provider_label: "Anthropic".into(),
        usage: Vec::new(),
        local: None,
    };
    let value = serde_json::to_value(PiUsageQuota {
        accounts: vec![account],
    })
    .unwrap();
    let account = &value["accounts"][0];
    assert_eq!(account["id"], "a1");
    assert_eq!(account["current"], true);
    assert_eq!(account["refreshedAt"], serde_json::Value::Null);
    assert_eq!(account["provider"], "anthropic");
    assert_eq!(account["providerLabel"], "Anthropic");
}

/// pi's answer of `provider` asked directly at `at`, with `tokens` of output.
fn answered(id: &str, provider: &str, at: i64, output: u64) -> Record {
    Record {
        id: id.into(),
        client: "pi".into(),
        source: "pi".into(),
        session_id: Some("fixture-session".into()),
        started_at: at,
        finished_at: Some(at + 1000),
        completed: output > 0,
        attempts: vec![Attempt {
            id: format!("{id}-attempt"),
            api_provider: Some(provider.into()),
            requested_model: Some("fixture-model".into()),
            outcome: if output > 0 { "completed" } else { "failed" }.into(),
            started_at: at,
            duration_ms: 1000,
            transport: "session_direct".into(),
            tokens: Tokens {
                input: Some(10),
                output: Some(output),
                ..Tokens::default()
            },
            ..Attempt::default()
        }],
        ..Record::default()
    }
}

#[tokio::test]
async fn a_period_tells_what_pi_sent_its_provider_while_the_account_held_the_login() {
    let (dir, usage) = setup("periods", logins(now() + HOUR));
    let at = now();
    // The Anthropic account took the login ten hours ago; before that
    // another one held it.
    let accounts_path = dir.path().join("pi-accounts.json");
    let mut accounts: Value = serde_json::from_slice(&fs::read(&accounts_path).unwrap()).unwrap();
    accounts["providers"]["anthropic"]["activations"] = json!([
        {"account": "periods-other", "sinceMs": at - 50 * HOUR},
        {"account": "periods-a", "sinceMs": at - 10 * HOUR},
    ]);
    fs::write(&accounts_path, accounts.to_string()).unwrap();
    // A provider of pi's under Anthropic's name that went through Vela.
    let mut through = answered("p-6", "anthropic", at - 20 * 60_000, 5);
    through.attempts[0].transport = "session".into();
    usage
        .query(|db| {
            db.write_batch(
                &[
                    // Within the five hours, the account's.
                    answered("p-1", "anthropic", at - 30 * 60_000, 5),
                    // Within the week only, the account's.
                    answered("p-2", "anthropic", at - 90 * 60_000 - 3 * HOUR, 5),
                    // Within the week, but the other account's.
                    answered("p-3", "anthropic", at - 20 * HOUR, 5),
                    // Another provider's.
                    answered("p-4", "relay", at - 30 * 60_000, 5),
                    // ChatGPT's, whose account no activations tell.
                    answered("p-5", "openai-codex", at - 30 * 60_000, 7),
                    through,
                ],
                None,
            )
        })
        .unwrap();
    let fake = Fake {
        claude: Mutex::new(vec![Ok(windows(40))]),
        ..Fake::default()
    };
    let (accounts, _) = ask(&fake, &dir, &usage, asked(true)).await;
    let requests = |account: &PiQuotaAccount| -> Vec<Option<u64>> {
        account
            .usage
            .iter()
            .map(|usage| usage.as_ref().map(|usage| usage.requests))
            .collect()
    };
    assert_eq!(requests(&accounts[0]), [Some(1), Some(2)]);
    assert_eq!(accounts[0].usage[0].as_ref().unwrap().tokens, 15);
    assert_eq!(requests(&accounts[1]), [Some(1)]);
    assert!(accounts[2].usage.is_empty());
    // The tray is told the quota alone.
    let tray = Asked {
        quota_only: true,
        asking: false,
        ..asked(false)
    };
    let (listed, _) = ask(&fake, &dir, &usage, tray).await;
    assert!(listed.iter().all(|account| account.usage.is_empty()));
}

#[tokio::test]
async fn google_ai_ultra_tells_its_use_and_when_its_allowance_ran_out() {
    let mut auth = logins(now() + HOUR);
    auth["google-ai-ultra"] = json!({"type": "oauth", "access": "fixture-ultra-token", "refresh": "fixture", "expires": now() + HOUR});
    let (dir, usage) = setup("ultra", auth);
    let at = now();
    let exhausted = at - 2 * HOUR;
    usage
        .query(|db| {
            db.write_batch(
                &[
                    answered("u-1", "google-ai-ultra", at - 3 * HOUR, 5),
                    answered("u-2", "google-ai-ultra", exhausted - 1000, 0),
                    // Older than the thirty days.
                    answered("u-3", "google-ai-ultra", at - 40 * 24 * HOUR, 5),
                ],
                None,
            )?;
            db.save_pi_allowance(&crate::usage::pi_sessions::Exhausted {
                provider: "google-ai-ultra".into(),
                at: exhausted,
                resets_at: Some(at + 24 * HOUR),
            })
        })
        .unwrap();
    let fake = Fake {
        claude: Mutex::new(vec![Ok(windows(40)), Ok(windows(40))]),
        ..Fake::default()
    };
    let ultra = |accounts: &[PiQuotaAccount]| {
        accounts
            .iter()
            .find(|account| account.provider == "google-ai-ultra")
            .cloned()
            .unwrap()
    };
    let (accounts, _) = ask(&fake, &dir, &usage, asked(true)).await;
    let card = ultra(&accounts);
    assert_eq!(card.provider_label, "Google AI Ultra");
    assert_eq!(card.account.note.as_deref(), Some(NO_QUOTA_API));
    assert!(card.account.tracks.is_empty());
    let local = card.local.unwrap();
    assert_eq!(local.usage.requests, 2);
    assert_eq!(
        (local.exhausted_at, local.resets_at),
        (Some(exhausted), Some(at + 24 * HOUR))
    );
    // Not asked of Google, nor in the tray.
    assert!(!fake
        .asked
        .lock()
        .iter()
        .any(|asked| asked.contains("ultra")));
    // A request it answered since says the allowance is back.
    usage
        .query(|db| db.write_batch(&[answered("u-4", "google-ai-ultra", at - HOUR, 5)], None))
        .unwrap();
    let (accounts, _) = ask(&fake, &dir, &usage, asked(true)).await;
    let local = ultra(&accounts).local.unwrap();
    assert_eq!(local.usage.requests, 3);
    assert_eq!((local.exhausted_at, local.resets_at), (None, None));
}

/// What Claude answers one ask with: the periods, or why not and from when
/// it may be asked again.
type Told = std::result::Result<Vec<Window>, (&'static str, Option<i64>)>;
/// Answers in place of Claude, each ask only once it is told what to: asks
/// under way at once come back in whatever order they are told.
#[derive(Default)]
struct Gated {
    answers: Mutex<Vec<tokio::sync::oneshot::Receiver<Told>>>,
    asked: Mutex<usize>,
}
impl Ask for Gated {
    async fn chatgpt(&self, _: &QuotaLogin) -> Result<codex_quota::Quota> {
        Err(failure("ChatGPT is not asked here"))
    }
    async fn claude(
        &self,
        _: &str,
    ) -> std::result::Result<claude_quota::Answer, claude_quota::Unanswered> {
        *self.asked.lock() += 1;
        let answer = {
            let mut answers = self.answers.lock();
            (!answers.is_empty()).then(|| answers.remove(0))
        };
        let told = match answer {
            Some(answer) => answer.await.unwrap(),
            None => Err(("Claude was asked once too often", None)),
        };
        match told {
            Ok(windows) => Ok(claude_quota::Answer {
                windows,
                extra: None,
                breakdown: Vec::new(),
            }),
            Err((message, retry_at)) => Err(claude_quota::Unanswered {
                error: failure(message),
                retry_at,
            }),
        }
    }
}

#[tokio::test]
async fn claude_telling_one_ask_to_wait_holds_whatever_another_comes_back_with_after() {
    use futures_util::FutureExt;
    const LIMITED: &str = "Claude 额度查询受限，请稍后重试";
    let later: [(&str, Told); 2] = [
        ("raced-read", Ok(windows(40))),
        (
            "raced-failed",
            Err(("Claude 额度服务暂不可用，请重试", None)),
        ),
    ];
    for (prefix, after) in later {
        let (dir, usage) = setup(prefix, logins(now() + HOUR));
        let (limited, first_answer) = tokio::sync::oneshot::channel();
        let (answered, second_answer) = tokio::sync::oneshot::channel();
        let gated = Gated {
            answers: Mutex::new(vec![first_answer, second_answer]),
            ..Gated::default()
        };
        let home = dir.path().join("agent");
        let key = format!("{prefix}-a");
        let anew = Asked {
            only: Some(&key),
            ..asked(true)
        };
        // The page and the tray ask at once. Claude tells the first it was
        // asked too often, and only then answers the second.
        let mut first = std::pin::pin!(quotas(&gated, &usage, &home, dir.path(), anew));
        let mut second = std::pin::pin!(quotas(&gated, &usage, &home, dir.path(), anew));
        assert!(first.as_mut().now_or_never().is_none());
        assert!(second.as_mut().now_or_never().is_none());
        limited.send(Err((LIMITED, Some(now() + HOUR)))).unwrap();
        let (told, _) = first.await;
        assert_eq!(told[0].account.note.as_deref(), Some(LIMITED), "{prefix}");
        answered.send(after).unwrap();
        let (last, _) = second.await;
        // Whoever asks anew before then is told what came back last, and
        // Claude is left alone.
        let (again, _) = quotas(&gated, &usage, &home, dir.path(), anew).await;
        assert_eq!(*gated.asked.lock(), 2, "{prefix}");
        assert_eq!(again, last, "{prefix}");
    }
}
