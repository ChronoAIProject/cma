use cmaeg_telegram::{parse_bot_identity, positive_id, route, route_chat, valid_token, Error};
use serde_json::json;

#[test]
fn routes_keep_exact_bot_and_canonical_nonzero_chat() {
    assert_eq!(route("77", "-100"), "telegram:77:-100");
    assert_eq!(route_chat("telegram:77:-100", "77"), Some("-100"));
    for value in [
        "telegram:77:0",
        "telegram:77:01",
        "telegram:77:+1",
        "telegram:77:-0",
        "telegram:77:1:2",
        "telegram:88:1",
        "telegram:77:9223372036854775808",
        "telegram:77: 1",
    ] {
        assert_eq!(route_chat(value, "77"), None, "{value}");
    }
    // route formats input; it does not validate the bot component.
    assert_eq!(route_chat(&route("opaque", "1"), "opaque"), Some("1"));
}

#[test]
fn token_rules_do_not_gain_canonical_id_requirements() {
    for value in ["77:fixture", "077:fixture", "+77:fixture", "77:a_B-9"] {
        assert!(valid_token(value), "{value}");
    }
    for value in [
        "0:key",
        "-1:key",
        "77:",
        "77:a/b",
        "77:a:b",
        "77:é",
        "9223372036854775808:key",
        " 77:key",
    ] {
        assert!(!valid_token(value), "{value}");
    }
    assert!(valid_token(&format!("77:{}", "a".repeat(256))));
    assert!(!valid_token(&format!("77:{}", "a".repeat(257))));
    assert_eq!(positive_id(&json!(1)), Ok("1".to_owned()));
    for value in [
        json!(0),
        json!(-1),
        json!("1"),
        json!(1.5),
        json!(true),
        json!(u64::MAX),
    ] {
        assert_eq!(positive_id(&value), Err(Error::Unconfirmed));
    }
}

#[test]
fn identity_keeps_absent_versus_null_username() {
    let mut value = json!({"is_bot":true,"id":77,"first_name":"Fixture"});
    let identity = parse_bot_identity(&value).unwrap();
    assert_eq!(identity.id, "77");
    assert!(identity.username.is_none());
    assert!(!identity.can_manage_bots);
    value["username"] = json!(null);
    assert!(matches!(
        parse_bot_identity(&value),
        Err(Error::Unconfirmed)
    ));
    for username in ["abcd", "bad-name", "ééééé"] {
        value["username"] = json!(username);
        assert!(parse_bot_identity(&value).is_err());
    }
    value["username"] = json!("valid_bot");
    value["can_manage_bots"] = json!(true);
    assert!(parse_bot_identity(&value).unwrap().can_manage_bots);
    value["first_name"] = json!("é".repeat(129));
    assert!(parse_bot_identity(&value).is_err());
    value["first_name"] = json!(" ");
    assert!(parse_bot_identity(&value).is_ok());
}
