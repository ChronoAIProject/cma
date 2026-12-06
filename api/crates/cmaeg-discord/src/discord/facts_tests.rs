use super::facts::{bool_fact, mentions, reply_author, snowflake, FactError};
use serde_json::{json, Value};

#[test]
fn sender_flags_distinguish_absence_from_malformed_facts() {
    assert_eq!(bool_fact(&json!({}), "bot"), Ok(false));
    assert_eq!(bool_fact(&json!({"bot":false}), "bot"), Ok(false));
    assert_eq!(bool_fact(&json!({"bot":true}), "bot"), Ok(true));
    for value in [Value::Null, json!(0), json!("false"), json!([])] {
        assert_eq!(
            bool_fact(&json!({"bot":value}), "bot"),
            Err(FactError::Invalid)
        );
    }
}

#[test]
fn mentions_preserve_unknown_bot_and_legacy_numeric_identity_rules() {
    assert_eq!(mentions(&json!({}), None), Ok(None));
    assert_eq!(mentions(&json!({}), Some("77")), Ok(Some(false)));
    assert_eq!(
        mentions(&json!({"mentions":null}), None),
        Err(FactError::Invalid)
    );
    let raw = json!({"mentions":[{"id":"077"},{"id":77},{"id":"77"}]});
    assert_eq!(mentions(&raw, Some("77")), Ok(Some(true)));
    assert_eq!(mentions(&raw, Some("077")), Ok(Some(true)));
    assert_eq!(mentions(&raw, Some("78")), Ok(Some(false)));
    assert_eq!(snowflake(&json!("77")), Ok("77"));
    for value in [json!("077"), json!(""), json!(77), json!("x")] {
        assert!(snowflake(&value).is_err());
    }
}

#[test]
fn reply_author_requires_exact_message_and_channel_evidence() {
    for raw in [json!({}), json!({"referenced_message":null})] {
        assert_eq!(reply_author(&raw, "800", "99", Some("77")), Ok(None));
    }
    let raw = json!({"referenced_message":{"id":"800","channel_id":"99","author":{"id":"77"}},"message_reference":{"channel_id":"99"}});
    assert_eq!(reply_author(&raw, "800", "99", Some("77")), Ok(Some(true)));
    assert_eq!(reply_author(&raw, "800", "99", Some("78")), Ok(Some(false)));
    assert_eq!(reply_author(&raw, "800", "99", None), Ok(None));
    for pointer in [
        "/referenced_message/id",
        "/referenced_message/channel_id",
        "/message_reference/channel_id",
    ] {
        let mut changed = raw.clone();
        *changed.pointer_mut(pointer).unwrap() = json!("999");
        assert_eq!(
            reply_author(&changed, "800", "99", Some("77")),
            Err(FactError::Identity)
        );
    }
    let mut changed = raw;
    changed["referenced_message"]["author"]["id"] = json!(77);
    assert_eq!(
        reply_author(&changed, "800", "99", Some("77")),
        Err(FactError::Invalid)
    );
}
