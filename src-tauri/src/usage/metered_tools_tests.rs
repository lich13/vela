//! DeepSeek's OCR, ASR, TTS and document parsing are charged by what each
//! request served: pages, seconds of speech heard, characters spoken. A
//! request priced later, kept one by one or in a day's rollup, costs what
//! it would have as it ended, and one whose answer counted nothing stays
//! unpriced.
//!
//! Every fixture is synthetic and lives in a private temporary directory.

use super::{model::*, pricing::Pricing, store::Store, tool_use::ToolUse};

const AT: i64 = 1_793_900_000_000;

fn request(id: &str, operation: Operation, counted: Option<ToolUse>) -> Record {
    Record {
        id: safe_id(id),
        client: "dsh".into(),
        source: "proxy".into(),
        started_at: AT,
        finished_at: Some(AT + 1000),
        completed: true,
        attempts: vec![Attempt {
            id: safe_id(&format!("{id}-attempt")),
            provider: Some("fixture-provider".into()),
            started_at: AT,
            duration_ms: 1000,
            status: Some(200),
            outcome: "success".into(),
            operation,
            tool_use: counted,
            ..Default::default()
        }],
        ..Default::default()
    }
}
fn pages(n: u32) -> Option<ToolUse> {
    Some(ToolUse {
        pages: Some(n),
        ..ToolUse::default()
    })
}
fn heard(ms: u64) -> Option<ToolUse> {
    Some(ToolUse {
        audio_ms: Some(ms),
        ..ToolUse::default()
    })
}
fn spoken(characters: u64) -> Option<ToolUse> {
    Some(ToolUse {
        characters: Some(characters),
        ..ToolUse::default()
    })
}

#[test]
fn each_is_charged_by_its_own_unit_at_deepseeks_rate() {
    let price = |operation, counted| {
        request("fixture", operation, counted).attempts[0]
            .request_price("dsh")
            .map(|price| price.cost)
    };
    assert_eq!(price(Operation::Ocr, pages(2)).as_deref(), Some("0.00045"));
    assert_eq!(
        price(Operation::DocumentParse, pages(1000)).as_deref(),
        Some("0.225")
    );
    // A part of a second is a second.
    assert_eq!(
        price(Operation::Asr, heard(1)).as_deref(),
        Some("0.000016111111")
    );
    assert_eq!(
        price(Operation::Asr, heard(3_600_000)).as_deref(),
        Some("0.058")
    );
    assert_eq!(
        price(Operation::Tts, spoken(10_000)).as_deref(),
        Some("0.225")
    );
    // What was not counted is not charged by a guess.
    for operation in [
        Operation::Ocr,
        Operation::Asr,
        Operation::Tts,
        Operation::DocumentParse,
    ] {
        assert_eq!(price(operation, None), None, "{operation:?}");
        assert_eq!(price(operation, Some(ToolUse::default())), None);
        assert_eq!(operation.request_rate("dsh"), None);
        // Only DSH's providers are DeepSeek's.
        assert_eq!(operation.rate("codex"), None);
        assert!(operation.rate("dsh").is_some());
    }
    // A failure costs nothing, whatever it counted.
    let mut failed = request("failed", Operation::Ocr, pages(2));
    failed.attempts[0].outcome = "failure".into();
    assert_eq!(failed.attempts[0].request_price("dsh"), None);
    // The multiplier applies as to any price.
    let mut doubled = request("doubled", Operation::Tts, spoken(20));
    doubled.attempts[0].cost_multiplier = "2".into();
    let price = doubled.attempts[0].request_price("dsh").unwrap();
    assert_eq!(price.cost, "0.0009");
    assert_eq!(price.multiplier, "2");
    assert_eq!(
        price.basis,
        Some(serde_json::json!({
            "operation": "tts", "unit": "character", "quantity": 20,
            "per": 10000, "cost_per_10000_characters": "0.225"
        }))
    );
}

#[test]
fn history_is_priced_as_each_request_would_have_been_and_never_by_a_sum() {
    let dir = tempfile::tempdir().unwrap();
    let pricing = Pricing::new(&dir.path().join("prices")).unwrap();
    // A price a request already has is what it was charged: it stays.
    let mut priced = request("ocr-priced", Operation::Ocr, pages(4));
    priced.attempts[0].price =
        request("other", Operation::Ocr, pages(9)).attempts[0].request_price("dsh");
    let rows = [
        request("ocr", Operation::Ocr, pages(2)),
        request("ocr-uncounted", Operation::Ocr, None),
        // Two alike share a day's rollup: 3.2 seconds are 4 each, 8 in all,
        // not the 7 that 6.4 seconds together would be.
        request("asr-one", Operation::Asr, heard(3200)),
        request("asr-two", Operation::Asr, heard(3200)),
        request("asr-uncounted", Operation::Asr, None),
        request("tts", Operation::Tts, spoken(10)),
        request("parse", Operation::DocumentParse, pages(3)),
        request("parse-uncounted", Operation::DocumentParse, None),
        priced,
    ];
    let expected = |row: &Record| {
        row.attempts[0]
            .price
            .clone()
            .or_else(|| row.attempts[0].request_price(&row.client))
            .map(|price| (price.cost, price.rates, price.version, price.model))
    };
    let costs: Vec<_> = rows
        .iter()
        .map(|row| expected(row).map(|price| price.0))
        .collect();
    assert_eq!(
        costs,
        [
            Some("0.00045".to_owned()),
            None,
            Some("0.000064444444".to_owned()),
            Some("0.000064444444".to_owned()),
            None,
            Some("0.000225".to_owned()),
            Some("0.000675".to_owned()),
            None,
            Some("0.002025".to_owned()),
        ]
    );
    let total = decimal("0.00045").unwrap()
        + decimal("0.000064444444").unwrap() * rust_decimal::Decimal::from(2)
        + decimal("0.000225").unwrap()
        + decimal("0.000675").unwrap()
        + decimal("0.002025").unwrap();

    // Priced while its records are still kept one by one.
    let mut live = Store::open(&dir.path().join("live")).unwrap();
    live.write_batch(&rows, None).unwrap();
    live.backfill(&pricing).unwrap();
    for row in &rows {
        let saved = live.detail(&row.id).unwrap();
        assert_eq!(saved.attempts[0].tool_use, row.attempts[0].tool_use);
        assert_eq!(
            saved.attempts[0].price.clone().map(|price| (
                price.cost,
                price.rates,
                price.version,
                price.model
            )),
            expected(row),
            "{}",
            row.id
        );
    }
    let totals = live.dashboard(&Filter::default()).unwrap().totals;
    assert_eq!((totals.requests, totals.unpriced), (9, 3));
    assert_eq!(decimal(&totals.cost), Some(total));

    // Priced after they went into a day's rollups: the sums are the same.
    let mut archived = Store::open(&dir.path().join("archived")).unwrap();
    archived.write_batch(&rows, None).unwrap();
    archived
        .archive_batch(&rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>())
        .unwrap();
    archived.backfill(&pricing).unwrap();
    let late = archived.dashboard(&Filter::default()).unwrap().totals;
    assert_eq!((late.requests, late.unpriced), (9, 3));
    assert_eq!(decimal(&late.cost), Some(total));
}
