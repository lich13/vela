use super::*;
use serde_json::json;

fn node() -> Value {
    json!({"name": "Vela"})
}

#[test]
fn comments_and_trailing_commas_turn_to_spaces_of_the_same_length_and_strings_stay() {
    let raw = "\u{feff}{ // line\r\n  \"a\": \"http://x.example.invalid//v1 /* not */ ,}\", /* block\n  */\n  \"b\": [1, 2,],\n}";
    let (blanked, blocks) = blank(raw);
    assert_eq!(blanked.len(), raw.len());
    assert!(blocks);
    assert_eq!(
        blanked,
        raw.replace('\u{feff}', "   ")
            .replace("// line", "       ")
            .replace("/* block\n  */", "        \n    ")
            .replace("2,]", "2 ]")
            .replace("],\n}", "] \n}")
    );
    let value: Value = serde_json::from_str(&blanked).unwrap();
    assert_eq!(
        value,
        json!({"a": "http://x.example.invalid//v1 /* not */ ,}", "b": [1, 2]})
    );
    // pi's own syntax alone: no block comment to warn of.
    assert!(!blank("{\"a\": 1, // x\n}").1);
    // An escaped quote does not end a string.
    let escaped = r#"{"a": "\" // ,}"}"#;
    assert_eq!(blank(escaped).0, escaped);
    // A block comment left open runs to the end.
    let (open, blocks) = blank("{\"a\": [1, /* open");
    assert!(blocks);
    assert_eq!(open, format!("{{\"a\": [1,{}", " ".repeat(8)));
    // A comma that is not the last stays.
    assert_eq!(
        blank("[1, // x\n 2]").0,
        format!("[1,{}\n 2]", " ".repeat(5))
    );
}

#[test]
fn a_node_takes_the_place_of_the_one_there_and_every_other_byte_stays() {
    let raw = "{\r\n  // pi\r\n  \"providers\": {\r\n    \"a\": {\"baseUrl\": \"http://a.example.invalid//v1\"}, // keep\r\n    /* block */\r\n    \"vela\": {\"old\": 1},\r\n  },\r\n}\r\n";
    let models = Models::parse(raw).unwrap();
    assert!(models.block_comments);
    assert_eq!(models.node(NODE), Some(&json!({"old": 1})));
    let out = models.with_node(NODE, &node()).unwrap();
    assert_eq!(
        out,
        raw.replace("{\"old\": 1}", "{\r\n      \"name\": \"Vela\"\r\n    }")
    );
    assert_eq!(Models::parse(&out).unwrap().node(NODE), Some(&node()));
}

#[test]
fn a_node_is_added_in_the_file_s_own_layout() {
    // Tabs, after the last provider.
    let raw = "{\n\t\"providers\": {\n\t\t\"a\": {}\n\t}\n}\n";
    assert_eq!(
        Models::parse(raw).unwrap().with_node(NODE, &node()).unwrap(),
        "{\n\t\"providers\": {\n\t\t\"a\": {},\n\t\t\"vela\": {\n\t\t\t\"name\": \"Vela\"\n\t\t}\n\t}\n}\n"
    );
    // No providers yet.
    let raw = "{\n  \"$schema\": \"https://pi.dev/schemas/models.schema.json\"\n}\n";
    assert_eq!(
        Models::parse(raw).unwrap().with_node(NODE, &node()).unwrap(),
        "{\n  \"$schema\": \"https://pi.dev/schemas/models.schema.json\",\n  \"providers\": {\n    \"vela\": {\n      \"name\": \"Vela\"\n    }\n  }\n}\n"
    );
    // An empty one, written anew where nothing is written in it.
    let raw = "{\n  \"providers\": {}\n}\n";
    assert_eq!(
        Models::parse(raw)
            .unwrap()
            .with_node(NODE, &node())
            .unwrap(),
        "{\n  \"providers\": {\n    \"vela\": {\n      \"name\": \"Vela\"\n    }\n  }\n}\n"
    );
    let raw = "{\n  \"providers\": { // none yet\n  }\n}\n";
    assert_eq!(
        Models::parse(raw).unwrap().with_node(NODE, &node()).unwrap(),
        "{\n  \"providers\": {\n    \"vela\": {\n      \"name\": \"Vela\"\n    } // none yet\n  }\n}\n"
    );
    // One line stays one line.
    assert_eq!(
        Models::parse(r#"{"providers":{"a":{}}}"#)
            .unwrap()
            .with_node(NODE, &node())
            .unwrap(),
        r#"{"providers":{"a":{}, "vela": {"name":"Vela"}}}"#
    );
    // After a trailing comma and a comment the file keeps both.
    let raw = "{\n  \"providers\": {\n    \"a\": {}, // a\n  },\n}\n";
    let out = Models::parse(raw)
        .unwrap()
        .with_node(NODE, &node())
        .unwrap();
    assert_eq!(
        out,
        "{\n  \"providers\": {\n    \"a\": {},\n    \"vela\": {\n      \"name\": \"Vela\"\n    }, // a\n  },\n}\n"
    );
    // A file of none is the node alone.
    assert_eq!(
        fresh(NODE, &node()),
        "{\n  \"providers\": {\n    \"vela\": {\n      \"name\": \"Vela\"\n    }\n  }\n}\n"
    );
}

#[test]
fn taking_the_node_out_leaves_the_neighbours_and_their_comments() {
    for (raw, expected) in [
        // Its line goes with it, and the comma after it.
        (
            "{\n  \"providers\": {\n    \"vela\": {\"x\": 1},\n    \"a\": {}\n  }\n}\n",
            "{\n  \"providers\": {\n    \"a\": {}\n  }\n}\n",
        ),
        // Last: the comma before it, where only space stands between.
        (
            "{\r\n  \"providers\": {\r\n    \"a\": {},\r\n    \"vela\": {\r\n      \"x\": 1\r\n    }\r\n  }\r\n}\r\n",
            "{\r\n  \"providers\": {\r\n    \"a\": {}\r\n  }\r\n}\r\n",
        ),
        // A comment in between stays, and the comma before it with it.
        (
            "{\n  \"providers\": {\n    \"a\": {}, // a\n    \"vela\": {\"x\": 1}\n  }\n}\n",
            "{\n  \"providers\": {\n    \"a\": {}, // a\n  }\n}\n",
        ),
        // A comment after it stays too.
        (
            "{\n  \"providers\": {\n    \"a\": {},\n    \"vela\": {\"x\": 1}, // vela\n    \"b\": {},\n  },\n}\n",
            "{\n  \"providers\": {\n    \"a\": {}, // vela\n    \"b\": {},\n  },\n}\n",
        ),
        // First and alone on its line, a comment after it.
        (
            "{\n  \"providers\": {\n    \"vela\": {\"x\": 1}, // vela\n    \"b\": {}\n  }\n}\n",
            "{\n  \"providers\": {\n    // vela\n    \"b\": {}\n  }\n}\n",
        ),
        // Alone.
        (
            "{\n  \"providers\": {\n    \"vela\": {\"x\": 1}\n  }\n}\n",
            "{\n  \"providers\": {\n  }\n}\n",
        ),
        // On one line.
        (
            r#"{"providers":{"a":{},"vela":{"x":1}}}"#,
            r#"{"providers":{"a":{}}}"#,
        ),
    ] {
        let out = Models::parse(raw).unwrap().without(NODE).unwrap().unwrap();
        assert_eq!(out, expected, "{raw}");
    }
    assert_eq!(
        Models::parse("{\"providers\": {\"a\": {}}}")
            .unwrap()
            .without(NODE)
            .unwrap(),
        None
    );
    // What the gateway made, the node taken out again, is an empty shell.
    let made = Models::parse(&fresh(NODE, &node()))
        .unwrap()
        .without(NODE)
        .unwrap()
        .unwrap();
    assert!(is_shell(&made));
    assert!(!is_shell("{\n  // mine\n  \"providers\": {}\n}\n"));
    assert!(!is_shell("{\"providers\": {\"a\": {}}}"));
}

#[test]
fn a_node_put_in_and_taken_out_again_leaves_the_file_as_it_was() {
    for raw in [
        "{\r\n  // mine\r\n  \"providers\": {\r\n    \"own\": {\"models\": [{\"id\": \"m\",},],}, // trailing\r\n  },\r\n}\r\n",
        "{\n  \"providers\": {\n    \"a\": {}, /* a */\n    \"b\": {}\n  }\n}\n",
        "{\n\t\"providers\": {\n\t\t\"a\": {}\n\t}\n}\n",
        "{\"providers\":{\"a\":{}}}",
        "{ \"providers\": { \"a\": {} } }",
    ] {
        let out = Models::parse(raw).unwrap().with_node(NODE, &node()).unwrap();
        let back = Models::parse(&out).unwrap().without(NODE).unwrap().unwrap();
        assert_eq!(back, raw, "{out}");
    }
}

#[test]
fn each_node_is_put_in_and_taken_out_by_its_own_name_beside_the_others() {
    let raw = "{\n  // mine\n  \"providers\": {\n    \"own\": {}\n  }\n}\n";
    let codex = json!({"name": "Vela (Codex)"});
    let first = Models::parse(raw)
        .unwrap()
        .with_node(NODE, &node())
        .unwrap();
    let both = Models::parse(&first)
        .unwrap()
        .with_node("vela-codex", &codex)
        .unwrap();
    let models = Models::parse(&both).unwrap();
    assert_eq!(models.node(NODE), Some(&node()));
    assert_eq!(models.node("vela-codex"), Some(&codex));
    assert_eq!(models.node("vela-claude"), None);
    // One taken out leaves the other where it was.
    let back = models.without(NODE).unwrap().unwrap();
    let left = Models::parse(&back).unwrap();
    assert_eq!(left.node(NODE), None);
    assert_eq!(left.node("vela-codex"), Some(&codex));
    assert_eq!(left.without("vela-codex").unwrap().unwrap(), raw);
    // A file the gateway made holds the node under the name it was given.
    assert_eq!(
        serde_json::from_str::<Value>(&fresh("vela-dsh", &codex)).unwrap(),
        json!({"providers": {"vela-dsh": codex}})
    );
    // Any of the managed names twice is a file pi does not read as written.
    let error = Models::parse("{\"providers\": {\"vela-grok\": {}, \"vela-grok\": {}}}")
        .err()
        .unwrap();
    assert_eq!(error.code, code::CONFIG);
}

#[test]
fn a_file_that_cannot_be_read_as_pi_reads_it_is_refused() {
    for raw in [
        "",
        "[]",
        "{\"providers\": [] }",
        "{\"providers\": {\"vela\": {}, \"vela\": {}}}",
        "{\"providers\": {} \"x\": 1}",
    ] {
        let error = Models::parse(raw).err().unwrap_or_else(|| panic!("{raw}"));
        assert_eq!(error.code, code::CONFIG, "{raw}");
    }
}

#[test]
fn settings_change_only_the_keys_asked_and_keep_the_rest_of_the_bytes() {
    let raw = "{\n  \"theme\": \"dark\",\n  \"defaultProvider\": \"anthropic\",\n  \"enabledModels\": [\n    \"anthropic/*\"\n  ]\n}\n";
    let settings = Settings::parse(Some(raw)).unwrap();
    assert_eq!(settings.spelled(PROVIDER).as_deref(), Some("\"anthropic\""));
    assert_eq!(settings.spelled(MODEL), None);
    let next = settings
        .with(PROVIDER, Some("\"vela\""))
        .unwrap()
        .with(MODEL, Some("\"fixture-model\""))
        .unwrap()
        .with_pattern(&scope(NODE))
        .unwrap();
    assert_eq!(
        next.raw(),
        "{\n  \"theme\": \"dark\",\n  \"defaultProvider\": \"vela\",\n  \"enabledModels\": [\n    \"anthropic/*\",\n    \"vela/*\"\n  ],\n  \"defaultModel\": \"fixture-model\"\n}\n"
    );
    // Back as it was, byte for byte.
    let back = next
        .with(PROVIDER, Some("\"anthropic\""))
        .unwrap()
        .with(MODEL, None)
        .unwrap()
        .without_pattern(&scope(NODE))
        .unwrap();
    assert_eq!(back.raw(), raw);
    // A list on one line, and no list at all.
    let one = "{\"enabledModels\": [\"a\", 2]}";
    let added = Settings::parse(Some(one))
        .unwrap()
        .with_pattern(&scope(NODE))
        .unwrap();
    assert_eq!(added.raw(), "{\"enabledModels\": [\"a\", 2, \"vela/*\"]}");
    assert_eq!(added.without_pattern(&scope(NODE)).unwrap().raw(), one);
    assert!(Settings::parse(Some("{}"))
        .unwrap()
        .with_pattern(&scope(NODE))
        .is_err());
    assert!(Settings::parse(Some("{\"enabledModels\": []}"))
        .unwrap()
        .with_pattern(&scope(NODE))
        .is_err());
    // A file that is not there yet is written as pi writes one.
    let made = Settings::parse(None)
        .unwrap()
        .with(PROVIDER, Some("\"vela\""))
        .unwrap()
        .with(MODEL, Some("\"m\""))
        .unwrap();
    assert_eq!(
        made.raw(),
        "{\n  \"defaultProvider\": \"vela\",\n  \"defaultModel\": \"m\"\n}\n"
    );
    // Into an empty object on one line, and back out.
    let empty = Settings::parse(Some("{}")).unwrap();
    let made = empty
        .with(PROVIDER, Some("\"vela\""))
        .unwrap()
        .with(MODEL, Some("\"m\""))
        .unwrap();
    assert_eq!(
        made.raw(),
        "{ \"defaultProvider\": \"vela\", \"defaultModel\": \"m\"}"
    );
    let back = made
        .with(PROVIDER, None)
        .unwrap()
        .with(MODEL, None)
        .unwrap();
    assert_eq!(back.raw(), "{}");
    // A byte order mark stays where it was.
    let marked = Settings::parse(Some("\u{feff}{\"a\": 1}")).unwrap();
    assert_eq!(
        marked.with(MODEL, Some("\"m\"")).unwrap().raw(),
        "\u{feff}{\"a\": 1, \"defaultModel\": \"m\"}"
    );
    // Plain JSON only: pi reads it with JSON.parse.
    for raw in [
        "{\"a\": 1, // x\n}",
        "[]",
        "{\"defaultModel\": 1, \"defaultModel\": 2}",
    ] {
        assert_eq!(
            Settings::parse(Some(raw)).err().unwrap().code,
            code::CONFIG,
            "{raw}"
        );
    }
}
