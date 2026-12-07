use cmaeg_github::*;
use serde_json::json;

#[test]
fn sha256_and_record_identity_match_golden_lowercase_hex_digests() {
    assert_eq!(
        body_sha256(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        body_sha256(b"Hello, World!"),
        "dffd6021bb2bd5b0af676290809ec3a53191dd81c7f70a4b28688a362182986f"
    );
    assert_eq!(
        record_identity("delivery", &("gha_abc", "del-1")),
        "delivery_3153dcce4a04bd70589ae4457e5b392092f261f842bda197c935c9d98b16049c"
    );
    // Contains a 0x00 digest byte to verify two-digit zero-padded hex formatting.
    assert_eq!(
        record_identity("binding", &("gha_abc", 99_u64)),
        "binding_f21f666ee00ebf92c8c7211e52a7e5df1ca2380e896cc25ab7e4d1e6d813b2fe"
    );
    assert_eq!(
        record_identity("binding", &(42_u64, 99_u64)),
        "binding_3352e559e4930e581aba79aa39cf580f6b74bd665778739bd82d247427d19c34"
    );
    assert_eq!(
        record_identity("app-identity", &("github.com", 42_u64)),
        "app-identity_dcceec813bb4016f0d334525ef1dd4b28bf559848c7811ff4540eb52a358b641"
    );
    assert_eq!(
        record_identity("webhook-credential", &("gha_abc", 1_u64)),
        "webhook-credential_d756c4b97344af0d34f9a86a70e74f3621caced90b1745d49b5f444039019c5a"
    );
}

#[test]
fn duplicate_matches_requires_exact_event_and_fingerprint() {
    assert!(duplicate_matches("issues", "abc", "issues", "abc"));
    assert!(!duplicate_matches("issues", "abc", "pull_request", "abc"));
    assert!(!duplicate_matches("issues", "abc", "issues", "def"));
}

#[test]
fn pure_validators_preserve_exact_bounds_and_character_rules() {
    assert!(validate_idempotency_key(&"k".repeat(200)).is_ok());
    assert!(validate_idempotency_key("key-1_a/b:c~").is_ok());
    for bad in ["", &"k".repeat(201), "with space", "with\ttab", "é"] {
        assert_eq!(validate_idempotency_key(bad), Err(ValidationError::Invalid));
    }

    assert!(validate_display_name("My App").is_ok());
    assert!(validate_display_name(&"é".repeat(100)).is_ok());
    assert_eq!(
        validate_display_name(&format!("{}a", "é".repeat(100))),
        Err(ValidationError::Invalid)
    );
    for bad in ["", "   ", "\u{2003}", "app\nname", "app\u{85}name"] {
        assert_eq!(validate_display_name(bad), Err(ValidationError::Invalid));
    }

    assert!(validate_evidence_ref(&"é".repeat(256)).is_ok());
    assert_eq!(
        validate_evidence_ref(&"é".repeat(257)),
        Err(ValidationError::Invalid)
    );
    for bad in ["", " \t", "ref\nline", "ref\u{85}line"] {
        assert_eq!(validate_evidence_ref(bad), Err(ValidationError::Invalid));
    }

    assert_eq!(validate_list_apps_query(None, None), Ok(50));
    assert_eq!(validate_list_apps_query(Some("gha_abc-1"), Some(1)), Ok(1));
    assert_eq!(validate_list_apps_query(None, Some(100)), Ok(100));
    assert_eq!(
        validate_list_apps_query(None, Some(0)),
        Err(ValidationError::Invalid)
    );
    assert_eq!(
        validate_list_apps_query(None, Some(101)),
        Err(ValidationError::Invalid)
    );
    assert_eq!(
        validate_list_apps_query(Some("bad.cursor"), Some(10)),
        Err(ValidationError::Invalid)
    );

    assert!(validate_update_app_input(1, "Valid Name").is_ok());
    assert_eq!(
        validate_update_app_input(0, "Valid Name"),
        Err(ValidationError::Invalid)
    );
    assert_eq!(
        validate_update_app_input(1, "   "),
        Err(ValidationError::Invalid)
    );

    assert!(validate_verify_app_input(1, "ticket:123").is_ok());
    assert_eq!(
        validate_verify_app_input(0, "ticket:123"),
        Err(ValidationError::Invalid)
    );
    assert_eq!(
        validate_verify_app_input(1, "ticket\n123"),
        Err(ValidationError::Invalid)
    );

    assert!(validate_retire_app_input(1).is_ok());
    assert_eq!(validate_retire_app_input(0), Err(ValidationError::Invalid));
}

#[test]
fn payload_extractors_media_type_and_status_helpers_preserve_contract() {
    assert_eq!(
        extract_installation_id(&json!({"installation": {"id": 99}})),
        Ok(99)
    );
    assert_eq!(
        extract_installation_id(&json!({"installation": {"id": 0}})),
        Ok(0)
    );
    for bad in [
        json!({}),
        json!({"installation": {}}),
        json!({"installation": {"id": -1}}),
        json!({"installation": {"id": "99"}}),
    ] {
        assert_eq!(extract_installation_id(&bad), Err(ValidationError::Invalid));
    }

    assert_eq!(
        extract_repository_context(&json!({"repository": {"id": 1001, "owner": {"id": 123}}})),
        Ok(RepositoryContext {
            repository_id: 1001,
            owner_id: 123,
        })
    );
    for bad in [
        json!({"repository": {"id": 0, "owner": {"id": 123}}}),
        json!({"repository": {"id": 1001, "owner": {"id": 0}}}),
        json!({"repository": {"id": 1001}}),
        json!({}),
    ] {
        assert_eq!(
            extract_repository_context(&bad),
            Err(ValidationError::Invalid)
        );
    }

    assert_eq!(
        extract_optional_repository_id(&json!({"repository": {"id": 0}})),
        Some(0)
    );
    assert_eq!(extract_optional_repository_id(&json!({})), None);
    assert_eq!(extract_action(&json!({"action": "opened"})), Some("opened"));
    assert_eq!(extract_action(&json!({"action": 1})), None);

    assert!(is_lifecycle_event("installation"));
    assert!(is_lifecycle_event("installation_repositories"));
    assert!(is_lifecycle_event("repository"));
    assert!(!is_lifecycle_event("issues"));
    assert!(!is_lifecycle_event("ping"));

    for (ct, ce) in [
        ("application/json", None),
        ("Application/JSON", None),
        ("application/json; charset=utf-8", None),
        ("application/json; CHARSET=\"UTF-8\"", Some("identity")),
        ("application/json", Some("IDENTITY")),
    ] {
        assert_eq!(validate_webhook_media_type(ct, ce), Ok(()), "{ct:?} {ce:?}");
    }
    for (ct, ce) in [
        ("text/plain", None),
        ("application/json;", None),
        ("application/json; charset=iso-8859-1", None),
        ("application/json; charset=utf-8; extra=1", None),
        ("application/json; boundary=abc", None),
        ("application/json", Some("gzip")),
        ("application/json", Some(" identity ")),
    ] {
        assert_eq!(
            validate_webhook_media_type(ct, ce),
            Err(ValidationError::Invalid),
            "{ct:?} {ce:?}"
        );
    }

    assert!(webhook_returns_accepted(true, "pending"));
    assert!(webhook_returns_accepted(true, "accepted"));
    assert!(!webhook_returns_accepted(false, "pending"));
    assert!(!webhook_returns_accepted(false, "accepted"));
    assert!(!webhook_returns_accepted(true, "ignored"));
    assert!(!webhook_returns_accepted(true, "failed"));
}
