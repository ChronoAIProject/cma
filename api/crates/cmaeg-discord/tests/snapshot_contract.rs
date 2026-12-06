use cmaeg_discord::discord::{content, forward, GatewayError};
use serde_json::{json, Value};

fn message() -> Value {
    json!({"id":"700","channel_id":"99","author":{"id":"42"},
        "type":0,"content":"hello"})
}
fn rich() -> Value {
    let mut raw = message();
    raw["sticker_items"] = json!([{"id":"1","name":"Wave","format_type":3}]);
    raw
}
fn forwarded() -> Value {
    let mut raw = message();
    raw["message_reference"] =
        json!({"type":1,"message_id":"123","channel_id":"456","guild_id":"789"});
    raw["message_snapshots"] = json!([{"message":{
        "type":0,"content":"Original words","attachments":[],"embeds":[]
    }}]);
    raw
}

#[test]
fn strict_ids_are_not_gateway_snowflakes() {
    for bad in ["", "0", "001", "+1", "-1", "18446744073709551616", "１２"] {
        let mut raw = rich();
        raw["id"] = bad.into();
        assert!(content::Snapshot::capture(&raw).is_none());
        let mut raw = forwarded();
        raw["message_reference"]["message_id"] = bad.into();
        assert!(forward::Snapshot::capture(&raw).is_none());
    }
    let mut raw = rich();
    raw["id"] = "18446744073709551615".into();
    assert!(content::Snapshot::capture(&raw).is_some());
}

#[test]
fn retained_content_v1_roundtrips_and_rejects_tampering() {
    let raw = rich();
    let snapshot = content::Snapshot::capture(&raw).unwrap();
    let wire = serde_json::to_value(&snapshot).unwrap();
    assert_eq!(
        wire,
        json!({"version":1,"message_id":"700","channel_id":"99",
        "author_id":"42","facts":[{"kind":"sticker","id":"1","name":"Wave",
        "format":"lottie"}],"omitted":false})
    );
    let restored: content::Snapshot = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(snapshot.text(&raw).unwrap(), restored.text(&raw).unwrap());
    assert!(restored
        .text(&raw)
        .unwrap()
        .starts_with("hello\n\n[Discord"));
    for key in ["version", "message_id", "channel_id", "author_id"] {
        let mut corrupt = wire.clone();
        corrupt[key] = if key == "version" {
            json!(2)
        } else {
            json!("701")
        };
        let corrupt: content::Snapshot = serde_json::from_value(corrupt).unwrap();
        assert!(matches!(corrupt.text(&raw), Err(GatewayError::Protocol)));
    }
    let mut unknown = wire;
    unknown["future_field"] = true.into();
    assert!(serde_json::from_value::<content::Snapshot>(unknown).is_err());
}

#[test]
fn forward_digest_keeps_host_sha256_spelling_and_full_input_binding() {
    let mut raw = forwarded();
    let snapshot = forward::Snapshot::capture(&raw).unwrap();
    let wire = serde_json::to_value(&snapshot).unwrap();
    assert_eq!(
        wire["source_digest"],
        "sha256:ea51ba75acf5a611a32617ccba471d5203ba36d0c2ce22680ee61b32c9ceac29"
    );
    assert_eq!(wire["version"], 1);
    let restored: forward::Snapshot = serde_json::from_value(wire.clone()).unwrap();
    restored.verify(&raw).unwrap();
    raw["message_snapshots"][0]["message"]["attachments"] =
        json!([{"id":"500","url":"https://example.invalid/media"}]);
    let snapshot = forward::Snapshot::capture(&raw).unwrap();
    let rendered = snapshot.append(&raw, String::new()).unwrap();
    assert!(!rendered.contains("example.invalid"));
    raw["message_snapshots"][0]["message"]["attachments"][0]["url"] =
        "https://example.invalid/changed".into();
    assert!(matches!(snapshot.verify(&raw), Err(GatewayError::Protocol)));
    for key in ["version", "source_digest"] {
        let mut corrupt = wire.clone();
        corrupt[key] = if key == "version" {
            json!(2)
        } else {
            json!("sha256:changed")
        };
        let corrupt: forward::Snapshot = serde_json::from_value(corrupt).unwrap();
        assert!(corrupt.verify(&forwarded()).is_err());
    }
}

#[test]
fn rich_then_forward_preserves_outer_text_and_byte_budget() {
    let mut raw = forwarded();
    raw["sticker_items"] = rich()["sticker_items"].clone();
    let rich = content::Snapshot::capture(&raw).unwrap();
    let forward = forward::Snapshot::capture(&raw).unwrap();
    let text = rich.text(&raw).unwrap();
    let combined = forward.append(&raw, text.clone()).unwrap();
    assert!(combined.starts_with(&text));
    assert!(combined.contains("Original words"));
    raw["content"] = "x".repeat(32 * 1024).into();
    let text = rich.text(&raw).unwrap();
    assert_eq!(text.len(), 32 * 1024);
    assert_eq!(forward.append(&raw, text.clone()).unwrap(), text);
    assert!(forward.append(&raw, "x".repeat(32 * 1024 + 1)).is_err());
}

#[test]
fn poll_parser_rejects_duplicate_answers_and_invalid_expiry() {
    let mut raw = message();
    raw["poll"] = json!({"layout_type":1,"question":{"text":"Day?"},
        "answers":[{"answer_id":4,"poll_media":{"text":"Monday"}},
        {"answer_id":9,"poll_media":{"emoji":{"name":"moon"}}}],
        "expiry":"2026-10-30T00:00:00Z","allow_multiselect":true});
    assert!(content::Snapshot::capture(&raw).is_some());
    raw["poll"]["answers"][1]["answer_id"] = 4.into();
    assert!(content::Snapshot::capture(&raw).is_none());
    raw["poll"]["answers"][1]["answer_id"] = 9.into();
    raw["poll"]["expiry"] = "invalid".into();
    assert!(content::Snapshot::capture(&raw).is_none());
}
