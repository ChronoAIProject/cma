use cmaeg_github::*;
use serde_json::json;

#[test]
fn signature_uses_raw_bytes_and_accepts_a_rotating_secret() {
    let signature = "sha256=3a1e89e26b5313c14c8377a66e559dfce01c47492b9cf9d0b473e8474a68a803";
    let old = b"old-secret".as_slice();
    let current = b"fixture-secret".as_slice();
    assert!(verify_signature(signature, b"Hello, World!", [old, current]).is_ok());
    assert!(verify_signature(signature, b"Hello, World!", [current, old]).is_ok());
    assert!(verify_signature(signature, b"Hello, World!\n", [current]).is_err());
    assert!(verify_signature(signature, b"Hello, World!", []).is_err());
    assert!(verify_signature(&signature.to_uppercase(), b"Hello, World!", [current]).is_err());
    let upper_hex = format!("sha256={}", signature[7..].to_uppercase());
    assert!(verify_signature(&upper_hex, b"Hello, World!", [current]).is_ok());
    let plus_pair = format!("{}+3", &signature[..signature.len() - 2]);
    assert!(verify_signature(&plus_pair, b"Hello, World!", [current]).is_ok());
    assert_eq!(
        verify_signature(signature, b"Hello, World!", [old]),
        Err(ValidationError::Signature)
    );
    for invalid in ["", "sha256=00", "sha1=00"] {
        assert!(verify_signature(invalid, b"Hello, World!", [current]).is_err());
    }
    for suffix in [
        "z".repeat(64),
        " ".repeat(64),
        "é".repeat(32),
        format!("a{}a", "é".repeat(31)),
    ] {
        assert_eq!(
            verify_signature(&format!("sha256={suffix}"), b"Hello, World!", [current]),
            Err(ValidationError::Signature)
        );
    }
}

#[test]
fn ping_presence_and_integer_rules_are_preserved() {
    let mut ping = json!({"zen": "", "hook_id": 0, "hook": {}});
    assert!(validate_ping(&ping).is_ok());
    ping["action"] = serde_json::Value::Null;
    assert!(validate_ping(&ping).is_err());
    for invalid in [
        json!({"hook_id": 0, "hook": {}}),
        json!({"zen": null, "hook_id": 0, "hook": {}}),
        json!({"zen": "", "hook_id": -1, "hook": {}}),
        json!({"zen": "", "hook_id": "0", "hook": {}}),
        json!({"zen": "", "hook_id": 0, "hook": []}),
    ] {
        assert_eq!(validate_ping(&invalid), Err(ValidationError::Invalid));
    }
}

#[test]
fn unsupported_action_is_distinct_from_invalid_shape() {
    let mut payload = json!({"action": "future_action", "issue": {"id": 1, "number": 2}});
    assert_eq!(validate_event(&payload, "issues"), Ok(false));
    payload["action"] = "opened".into();
    assert_eq!(validate_event(&payload, "issues"), Ok(true));
    payload["comment"] = serde_json::Value::Null;
    assert_eq!(
        validate_event(&payload, "issues"),
        Err(ValidationError::Invalid)
    );
    assert_eq!(validate_event(&json!({}), "push"), Ok(false));
    assert!(validate_event(&json!({"issue": {}}), "push").is_err());
    assert!(!supported_action("push", "opened"));
    assert!(supported_action("issues", "deleted"));
    assert!(!supported_action("pull_request", "deleted"));
    assert!(supported_action("pull_request", "synchronize"));
}

#[test]
fn binding_bounds_duplicates_and_utf8_bytes_are_preserved() {
    let ids: Vec<u64> = (1..=256).collect();
    assert_eq!(validate_binding(1, Some(2), Some(&ids)), Ok(2));
    assert!(validate_binding(0, Some(2), Some(&ids)).is_err());
    assert!(validate_binding(1, None, Some(&ids)).is_err());
    assert!(validate_binding(1, Some(0), Some(&ids)).is_err());
    assert!(validate_binding(1, Some(2), None).is_err());
    for invalid in [vec![], vec![0], vec![1, 1], (1..=257).collect()] {
        assert!(validate_binding(1, Some(2), Some(&invalid)).is_err());
        assert!(validate_binding_verification(1, "audit", &invalid).is_err());
    }
    let unordered = [3, 1, 2];
    assert_eq!(validate_binding(1, Some(2), Some(&unordered)), Ok(2));
    assert_eq!(unordered, [3, 1, 2]);
    assert!(validate_binding_verification(1, &"é".repeat(256), &ids).is_ok());
    assert!(validate_binding_verification(1, &"é".repeat(257), &ids).is_err());
    assert!(validate_binding_verification(1, "audit\nref", &ids).is_err());
    assert!(validate_binding_verification(0, "audit", &ids).is_err());
    for evidence in ["", " \t", "\u{2003}", "audit\u{85}ref"] {
        assert!(validate_binding_verification(1, evidence, &ids).is_err());
    }
    assert!(valid_ref(&"a".repeat(128)));
    assert!(!valid_ref(&"a".repeat(129)));
    assert!(!valid_ref("é"));
    assert!(valid_ref("App_1-name"));
    for invalid in ["", "a.b", "a/b", "a b"] {
        assert!(!valid_ref(invalid));
    }
}

#[test]
fn projection_retains_serialized_shape_and_discards_user_text() {
    let payload = json!({
        "issue": {"id": 1, "number": 2, "html_url": "https://github.com/o/r/issues/2",
                  "title": "discard-title", "body": "discard-body", "state": "open"},
        "repository": {"id": 42, "full_name": "o/r"},
        "sender": {"login": "octocat", "type": "User"}
    });
    let projection =
        compact_projection(&payload, "app", "delivery", "issues", Some("opened"), 7).unwrap();
    let value = serde_json::to_value(&projection).unwrap();
    assert_eq!(
        value,
        json!({
            "delivery_id": "delivery", "event": "issues", "action": "opened", "installation_id": 7,
            "repository": {"id": 42, "full_name": "o/r"}, "number": 2,
            "html_url": "https://github.com/o/r/issues/2", "sender": {"login": "octocat", "type": "User"},
            "state": "open", "merged": null, "draft": null
        })
    );
    let _: GithubProjection = serde_json::from_value(value.clone()).unwrap();
    let mut unknown = value.clone();
    unknown["title"] = "no".into();
    assert!(serde_json::from_value::<GithubProjection>(unknown).is_err());
    for component in ["repository", "sender"] {
        let mut unknown = value.clone();
        unknown[component]["extra"] = true.into();
        assert!(serde_json::from_value::<GithubProjection>(unknown).is_err());
    }
    assert_eq!(
        serde_json::to_string(&projection).unwrap(),
        concat!(
            r#"{"delivery_id":"delivery","event":"issues","action":"opened","installation_id":7,"#,
            r#""repository":{"id":42,"full_name":"o/r"},"number":2,"#,
            r#""html_url":"https://github.com/o/r/issues/2","sender":{"login":"octocat","type":"User"},"#,
            r#""state":"open","merged":null,"draft":null}"#,
        )
    );
}

#[test]
fn projection_keeps_existing_url_policy_including_explicit_ports() {
    let mut payload = json!({
        "issue": {"number": 2, "html_url": "https://github.com:8443/o/r/issues/2"},
        "repository": {"id": 42, "full_name": "o/r"}, "sender": {"login": "octocat"}
    });
    assert!(compact_projection(&payload, "app", "d", "issues", None, 7).is_ok());
    for bad in [
        "http://github.com/x",
        "https://evil.test/x",
        "https://u@github.com/x",
        "https://:p@github.com/x",
        "https://github.com/x?q=1",
        "https://github.com/x#frag",
    ] {
        payload["issue"]["html_url"] = bad.into();
        assert!(compact_projection(&payload, "app", "d", "issues", None, 7).is_err());
    }
}

#[test]
fn event_confusion_guards_distinguish_absence_from_null() {
    for (event, object, other) in [
        ("issues", "issue", "pull_request"),
        ("pull_request", "pull_request", "issue"),
    ] {
        let mut payload = json!({"action": "opened"});
        payload[object] = json!({"id": 1, "number": 2});
        assert_eq!(validate_event(&payload, event), Ok(true));
        for field in ["comment", "review", "thread", other] {
            let mut invalid = payload.clone();
            invalid[field] = serde_json::Value::Null;
            assert_eq!(
                validate_event(&invalid, event),
                Err(ValidationError::Invalid)
            );
        }
        for field in ["id", "number"] {
            for value in [json!(0), json!(-1), json!("1"), json!(null)] {
                let mut invalid = payload.clone();
                invalid[object][field] = value;
                assert_eq!(
                    validate_event(&invalid, event),
                    Err(ValidationError::Invalid)
                );
            }
        }
        for action in [json!(null), json!(""), json!("bad.action")] {
            let mut invalid = payload.clone();
            invalid["action"] = action;
            assert_eq!(
                validate_event(&invalid, event),
                Err(ValidationError::Invalid)
            );
        }
    }
    assert_eq!(
        validate_event(&json!({"issue": null}), "push"),
        Err(ValidationError::Invalid)
    );
    assert_eq!(
        validate_event(&json!({"issue": null, "comment": null}), "push"),
        Ok(false)
    );
    for field in ["comment", "review", "thread"] {
        let mut payload = json!({"pull_request": null});
        assert_eq!(
            validate_event(&payload, "push"),
            Err(ValidationError::Invalid)
        );
        payload[field] = serde_json::Value::Null;
        assert_eq!(validate_event(&payload, "push"), Ok(false));
    }
}

#[test]
fn projection_bounds_optional_types_and_authority_boundary_are_preserved() {
    let payload = json!({
        "pull_request": {"number": 0, "html_url": "https://github.com/arbitrary-path",
                         "state": 7, "merged": "true", "draft": 1},
        "repository": {"id": 0, "full_name": "o/r"},
        "sender": {"login": "octocat", "type": false}
    });
    let project = |payload: &serde_json::Value| {
        compact_projection(payload, "app", "delivery", "pull_request", None, 0)
    };
    let projection = project(&payload).unwrap();
    assert_eq!(projection.installation_id, 0);
    assert_eq!(projection.repository.id, 0);
    assert_eq!(projection.number, 0);
    assert_eq!(projection.sender.r#type, None);
    assert_eq!(projection.state, None);
    assert_eq!(projection.merged, None);
    assert_eq!(projection.draft, None);
    assert!(serde_json::to_value(projection).unwrap()["action"].is_null());

    for (pointer, at_limit) in [
        ("/repository/full_name", format!("o/{}", "r".repeat(198))),
        ("/sender/login", "a".repeat(100)),
        ("/sender/type", "U".repeat(32)),
        ("/pull_request/state", "a".repeat(32)),
        (
            "/pull_request/html_url",
            format!("https://github.com/{}", "x".repeat(2029)),
        ),
    ] {
        let mut bounded = payload.clone();
        *bounded.pointer_mut(pointer).unwrap() = at_limit.clone().into();
        assert!(project(&bounded).is_ok(), "{pointer}");
        *bounded.pointer_mut(pointer).unwrap() = format!("{at_limit}a").into();
        assert!(project(&bounded).is_err(), "{pointer}");
    }
    for invalid in ["o", "/r", "o/", "o/r/extra", "é/r", "o/r!"] {
        let mut malformed = payload.clone();
        malformed["repository"]["full_name"] = invalid.into();
        assert!(project(&malformed).is_err());
    }
    for (pointer, invalid) in [
        ("/sender/login", ""),
        ("/sender/login", "é"),
        ("/sender/type", "User-Type"),
        ("/pull_request/state", "Open"),
    ] {
        let mut malformed = payload.clone();
        *malformed.pointer_mut(pointer).unwrap() = invalid.into();
        assert!(project(&malformed).is_err());
    }
}
