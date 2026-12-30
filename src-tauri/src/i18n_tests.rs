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
