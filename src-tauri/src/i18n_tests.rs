use super::*;

#[test]
fn the_machine_s_language_is_one_of_the_three() {
    for (tag, shown) in [
        ("zh-Hans-CN", Locale::Hans),
        ("zh-Hans-TW", Locale::Hans),
        ("zh-CN", Locale::Hans),
        ("zh-SG", Locale::Hans),
        ("zh", Locale::Hans),
        ("zh-Hant", Locale::Hant),
        ("zh-TW", Locale::Hant),
        ("zh_HK", Locale::Hant),
        ("en-US", Locale::English),
        ("ja-JP", Locale::English),
    ] {
        assert_eq!(Locale::of(tag), shown, "{tag}");
    }
}

#[test]
fn a_translation_places_the_values_and_the_word_for_a_count() {
    let values = ["1".to_owned(), "Codex".to_owned()];
    assert_eq!(
        fill("{1}: {0} {0|request|requests}", &values),
        "Codex: 1 request"
    );
    assert_eq!(
        fill("{0} {0|request|requests}", &["12".to_owned()]),
        "12 requests"
    );
    // What a value says is not read as a place.
    assert_eq!(fill("“{0}” {1}", &["{1}".into(), "x".into()]), "“{1}” x");
}

#[test]
fn a_sentence_is_known_by_what_stands_around_its_values() {
    let of = |key: &str, text: &str| -> Option<Vec<String>> {
        values(&parts(key), text).map(|v| v.into_iter().map(Into::into).collect())
    };
    assert_eq!(
        of("无法连接 {0}：{1}", "无法连接 tokyo：连接超时"),
        Some(vec!["tokyo".into(), "连接超时".into()])
    );
    assert_eq!(of("{0} 天后到期", "3 天后到期"), Some(vec!["3".into()]));
    assert_eq!(of("{0} 天后到期", "3 天前到期"), None);
    assert_eq!(of("额度 {0}", "剩余额度 3"), None);
}

#[test]
fn simplified_chinese_is_said_as_it_is_written() {
    assert_eq!(tr!("打开 Vela"), "打开 Vela");
    assert_eq!(tr!("等待{}秒", 3), "等待3秒");
    assert_eq!(said("任何一句话"), "任何一句话");
}

#[test]
fn a_text_is_said_in_english_with_the_terms_and_the_sentences_within_it() {
    let words = [
        ("打开 Vela", "Open Vela"),
        ("无限制", "Unlimited"),
        ("剩余 {0}", "{0} left"),
        ("连接超时", "The connection timed out"),
        ("无法连接 {0}：{1}", "Cannot connect to {0}: {1}"),
        ("其余 {0} 个请求", "{0} more {0|request|requests}"),
    ];
    in_english(&words, || {
        assert_eq!(locale(), Locale::English);
        assert_eq!(tr!("打开 Vela"), "Open Vela");
        assert_eq!(tr!("其余 {} 个请求", 1), "1 more request");
        assert_eq!(
            translated("其余 {0} 个请求", &["2".into()]).as_deref(),
            Some("2 more requests")
        );
        assert_eq!(translated("没有译文 {0}", &["2".into()]), None);
        assert_eq!(tr!("没有译文 {}", 2), "没有译文 2");
        assert_eq!(said("剩余 12 USD"), "12 USD left");
        assert_eq!(said("剩余 无限制"), "Unlimited left");
        assert_eq!(
            said("无法连接 打开 Vela：连接超时"),
            "Cannot connect to Open Vela: The connection timed out"
        );
        // An upstream's own words stay, at the end as in the middle.
        assert_eq!(
            said("无法连接 东京：boom 超时"),
            "Cannot connect to 东京: boom 超时"
        );
    });
    assert_eq!(translated("打开 Vela", &[]), None);
}

#[test]
fn a_sentence_of_vela_s_within_another_is_said_too() {
    let words = [
        ("{0} 在 {1} 秒内没有应答", "{0} did not answer within {1} s"),
        (
            "无法确认结果（{0}），请刷新",
            "Could not confirm the result ({0}). Reload.",
        ),
        ("{0} 失败", "{0} failed"),
    ];
    in_english(&words, || {
        assert_eq!(
            said("无法确认结果（tokyo 在 60 秒内没有应答），请刷新"),
            "Could not confirm the result (tokyo did not answer within 60 s). Reload."
        );
        // Too little of it is Vela's to say whose words they are.
        assert_eq!(
            said("无法确认结果（某某 失败），请刷新"),
            "Could not confirm the result (某某 失败). Reload."
        );
    });
}
