use super::*;
use serde_json::{Map, Value};

#[test]
fn golden_vectors_and_rfc4122_v4_variant_bits_are_stable() {
    let op = "op-golden-1";
    let discord = discord_nonce(op, 0);
    assert_eq!(discord, "3aaf2270f9c2617502b04944a");
    assert_eq!(discord.len(), 25);
    assert!(discord
        .bytes()
        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));

    let lark = lark_uuid(op, 0);
    assert_eq!(lark, "f1febd10-4a5e-4268-8f51-df4564b97425");
    assert_eq!(lark.len(), 36);
    assert_eq!(lark.as_bytes()[14], b'4');
    assert!(matches!(lark.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
    assert_eq!(uuid::Uuid::parse_str(&lark).unwrap().get_version_num(), 4);

    let webhook = custom_webhook_id(op, "https://receiver.example/events", 0);
    assert_eq!(webhook, "ea6d05e4-8744-4c29-b7dc-692ffda8219a");
    assert_eq!(webhook.len(), 36);
    assert_eq!(webhook.as_bytes()[14], b'4');
    assert!(matches!(webhook.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
    assert_eq!(
        uuid::Uuid::parse_str(&webhook).unwrap().get_version_num(),
        4
    );

    let relay = relay_idempotency_key(op, 0);
    assert_eq!(
        relay,
        "882cecaa391a2059adb27fed5ddfebb84c50812e089c017f897e9a68faf06c17"
    );
    assert_eq!(relay.len(), 64);
    assert!(relay
        .bytes()
        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));

    // Restart/repeat determinism across calls.
    assert_eq!(discord, discord_nonce(op, 0));
    assert_eq!(lark, lark_uuid(op, 0));
    assert_eq!(
        webhook,
        custom_webhook_id(op, "https://receiver.example/events", 0)
    );
    assert_eq!(relay, relay_idempotency_key(op, 0));
}

#[test]
fn framing_boundaries_domains_parts_targets_and_duplicate_sink_ordinals_separate_keys() {
    // Delimiter-collision resistance: JSON tuple framing separates ("a:b", "c") from ("a", "b:c").
    assert_ne!(
        custom_webhook_id("a:b", "c", 0),
        custom_webhook_id("a", "b:c", 0)
    );
    assert_ne!(
        custom_webhook_id("op", "https://a.example/x:0", 1),
        custom_webhook_id("op", "https://a.example/x", 1)
    );

    // Provider domains separate keys for identical operation + ordinal.
    let lark = lark_uuid("shared-op", 0);
    let webhook = custom_webhook_id("shared-op", "https://a.example/hook", 0);
    let discord = discord_nonce("shared-op", 0);
    let relay = relay_idempotency_key("shared-op", 0);
    assert_ne!(lark, webhook);
    assert_ne!(discord, &relay[..25]);

    // Distinct parts, targets, URLs, and duplicate URLs at different sink ordinals.
    assert_ne!(discord_nonce("op", 0), discord_nonce("op", 1));
    assert_ne!(discord_nonce("target-a", 0), discord_nonce("target-b", 0));
    assert_ne!(lark_uuid("op", 0), lark_uuid("op", 1));
    assert_ne!(lark_uuid("target-a", 0), lark_uuid("target-b", 0));
    assert_ne!(
        relay_idempotency_key("op", 0),
        relay_idempotency_key("op", 1)
    );
    assert_ne!(
        custom_webhook_id("op", "https://a.example/hook", 0),
        custom_webhook_id("op", "https://b.example/hook", 0)
    );
    assert_ne!(
        custom_webhook_id("op", "https://a.example/hook", 0),
        custom_webhook_id("op", "https://a.example/hook", 1)
    );

    // Every generated UUID sets RFC 4122 v4 + variant 1 bits across a wide sample.
    for ordinal in 0..64 {
        for id in [
            lark_uuid("sample", ordinal),
            custom_webhook_id("sample", "https://a.example/hook", ordinal),
        ] {
            let parsed = uuid::Uuid::parse_str(&id).unwrap();
            assert_eq!(parsed.get_version_num(), 4);
            assert_eq!(parsed.get_variant(), uuid::Variant::RFC4122);
        }
    }
}

#[test]
fn rfc3339_utc_formatting_and_cross_mode_canonical_json_bytes_are_exact() {
    assert_eq!(
        format_rfc3339_utc(1_700_000_000).as_deref(),
        Some("2023-11-14T22:13:20Z")
    );
    assert_eq!(format_rfc3339_utc(i64::MAX), None);
    assert_eq!(format_rfc3339_utc(i64::MIN), None);

    // Construct an object with non-alphabetical insertion order at top and nested levels.
    // Under both standalone (BTreeMap) and unified (serde_json/preserve_order IndexMap),
    // canonical_json must emit the exact same sorted-key bytes.
    let mut nested = Map::new();
    nested.insert("z_field".into(), Value::from(2));
    nested.insert("a_field".into(), Value::from(1));
    let mut outer = Map::new();
    outer.insert("time".into(), Value::from("2023-11-14T22:13:20Z"));
    outer.insert(
        "id".into(),
        Value::from("ea6d05e4-8744-4c29-b7dc-692ffda8219a"),
    );
    outer.insert("data".into(), Value::Object(nested));
    outer.insert("specversion".into(), Value::from("1.0"));

    assert_eq!(
        cmaeg_core::profile::canonical_json(Value::Object(outer)),
        r#"{"data":{"a_field":1,"z_field":2},"id":"ea6d05e4-8744-4c29-b7dc-692ffda8219a","specversion":"1.0","time":"2023-11-14T22:13:20Z"}"#
    );
}
