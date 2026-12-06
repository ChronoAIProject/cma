use cmaeg_delivery::relay_wire::{serialize_reply, valid_id};
use serde_json::json;

#[test]
fn reply_bytes_keep_null_metadata_and_optional_thread_flag() {
    let parse = |bytes: Vec<u8>| {
        let text = std::str::from_utf8(&bytes).expect("valid utf-8 JSON");
        assert!(!text.is_empty());
        serde_json::from_slice::<serde_json::Value>(&bytes).expect("valid JSON")
    };
    let plain = serialize_reply("m-1", "hello", None, false).unwrap();
    assert_eq!(
        parse(plain),
        json!({"message_id":"m-1","reply":{"metadata":null,"text":"hello"}})
    );
    let threaded = serialize_reply("m-1", "hello", None, true).unwrap();
    assert_eq!(
        parse(threaded),
        json!({"message_id":"m-1","reply":{"metadata":null,"text":"hello"},"thread_reply":true})
    );
    let markup = json!({"inline_keyboard":[[{"text":"Go", "url":"https://example.com"}]]});
    let with_markup = serialize_reply("m-1", "hello", Some(&markup), true).unwrap();
    assert_eq!(
        parse(with_markup),
        json!({"message_id":"m-1","reply":{"metadata":{"reply_markup":{"inline_keyboard":[[{"text":"Go","url":"https://example.com"}]]}},"text":"hello"},"thread_reply":true})
    );
    let escaped =
        serialize_reply("a\"b", "line\n雪", Some(&serde_json::Value::Null), false).unwrap();
    let escaped_str = std::str::from_utf8(&escaped).unwrap();
    assert!(escaped_str.contains(r#""message_id":"a\"b""#));
    assert!(escaped_str.contains(r#""text":"line\n雪""#));
    assert_eq!(
        parse(escaped),
        json!({"message_id":"a\"b","reply":{"metadata":{"reply_markup":null},"text":"line\n雪"}})
    );
}

#[test]
fn identifiers_use_byte_length_and_unicode_control_characters() {
    for valid in [
        " ".to_owned(),
        "\u{a0}".into(),
        "\u{200d}".into(),
        "x".repeat(512),
        "é".repeat(256),
    ] {
        assert!(valid_id(&valid), "{valid:?}");
    }
    for invalid in [
        String::new(),
        "x".repeat(513),
        "é".repeat(257),
        "\t".into(),
        "a\nb".into(),
        "\0".into(),
        "\u{7f}".into(),
        "\u{85}".into(),
        "\u{9f}".into(),
    ] {
        assert!(!valid_id(&invalid), "{invalid:?}");
    }
}
