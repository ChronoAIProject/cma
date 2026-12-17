use super::*;

fn sealed_json(keys: &MasterKeyRing, purpose: &str, value: &serde_json::Value) -> String {
    String::from_utf8(seal_connection(keys, purpose, &serde_json::to_vec(value).unwrap()).unwrap())
        .unwrap()
}

#[test]
fn challenge_authentication_checks_every_binding_time_bound_and_unknown_field_before_allocation() {
    let keys = keys();
    let verifier = Verifier::new(keys.clone(), ORIGIN);
    let raw = challenge_request(&keys, ORIGIN, PATH, 1000).unwrap();
    let opened = open_connection(&keys, CHALLENGE_PURPOSE, raw.as_bytes()).unwrap();
    let original: serde_json::Value = serde_json::from_slice(&opened.payload).unwrap();
    for (field, value) in [
        ("purpose", serde_json::json!(PURPOSE)),
        ("deployment", serde_json::json!("other")),
        ("method", serde_json::json!("GET")),
        ("path", serde_json::json!("/other")),
        ("issued_at", serde_json::json!(1006)),
        ("issued_at", serde_json::json!(i64::MIN)),
        ("expires_at", serde_json::json!(i64::MAX)),
        ("expires_at", serde_json::json!(1026)),
        ("expires_at", serde_json::json!(1000)),
        ("expires_at", serde_json::json!(999)),
        ("unknown", serde_json::json!(true)),
    ] {
        let mut payload = original.clone();
        payload[field] = value;
        let changed = sealed_json(&keys, CHALLENGE_PURPOSE, &payload);
        assert!(
            verifier
                .issue_challenge(peer("10.1.2.3"), &changed, PATH, 1000)
                .is_none(),
            "{field}"
        );
        assert!(verifier.challenges.lock().unwrap().pending.is_empty());
    }
    for ip in ["192.0.2.1", "2001:db8::1"] {
        assert!(verifier
            .issue_challenge(peer(ip), &raw, PATH, 1000)
            .is_none());
    }
    for bad in [
        String::new(),
        "unsigned".into(),
        format!("{raw}x"),
        "x".repeat(4097),
    ] {
        assert!(verifier
            .issue_challenge(peer("::1"), &bad, PATH, 1000)
            .is_none());
    }
    let wrong_key = challenge_request(&self::keys(), ORIGIN, PATH, 1000).unwrap();
    assert!(verifier
        .issue_challenge(peer("::1"), &wrong_key, PATH, 1000)
        .is_none());
    assert!(challenge_request(&keys, ORIGIN, PATH, i64::MAX).is_err());
    assert!(verifier.challenges.lock().unwrap().pending.is_empty());
    assert!(verifier
        .issue_challenge(peer("::1"), &raw, PATH, 1000)
        .is_some());
}

#[test]
fn challenge_lifetime_and_forward_skew_have_exact_boundaries() {
    let keys = keys();
    for (issued_at, expires_at, accepted) in [
        (1000, 1001, true),
        (1000, 1025, true),
        (1005, 1030, true),
        (1006, 1031, false),
        (975, 1000, false),
        (976, 1001, true),
    ] {
        let verifier = Verifier::new(keys.clone(), ORIGIN);
        let raw = sealed_json(
            &keys,
            CHALLENGE_PURPOSE,
            &serde_json::json!({
                "purpose":CHALLENGE_PURPOSE,"deployment":digest(ORIGIN.as_bytes()),
                "method":"POST","path":PATH,"issued_at":issued_at,"expires_at":expires_at,
            }),
        );
        let result = verifier.issue_challenge(peer("::1"), &raw, PATH, 1000);
        assert_eq!(result.is_some(), accepted, "{issued_at}..{expires_at}");
        if let Some((challenge, kid)) = result {
            assert_eq!(kid, 7);
            assert_eq!(challenge.expires_at, expires_at.min(1025));
        }
    }
}

#[test]
fn expired_challenges_cannot_be_extended_by_resealing_or_clock_rollback() {
    let keys = keys();
    let verifier = Verifier::new(keys.clone(), ORIGIN);
    let original = mint(&verifier, &keys, 1000);
    let extended = rewrite(&keys, &original, |t| {
        t.issued_at = 1025;
        t.expires_at = 1050;
    });
    assert!(verifier
        .authorize(peer("::1"), &extended, PATH, BODY, 1025)
        .is_none());
    assert!(verifier
        .authorize(peer("::1"), &original, PATH, BODY, 1000)
        .is_none());
    let raw = challenge_request(&keys, ORIGIN, PATH, 1000).unwrap();
    assert!(verifier
        .issue_challenge(peer("::1"), &raw, PATH, 1000)
        .is_none());
}

#[test]
fn tickets_reject_unknown_fields_and_pre_challenge_v2_format_without_consuming_challenge() {
    let keys = keys();
    let verifier = Verifier::new(keys.clone(), ORIGIN);
    let token = mint(&verifier, &keys, 1000);
    let opened = open_connection(&keys, PURPOSE, token.as_bytes()).unwrap();
    let original: serde_json::Value = serde_json::from_slice(&opened.payload).unwrap();
    for extra in [true, false] {
        let mut payload = original.clone();
        if extra {
            payload["unknown"] = serde_json::json!(true);
        } else {
            payload.as_object_mut().unwrap().remove("incarnation");
        }
        let bad = sealed_json(&keys, PURPOSE, &payload);
        assert!(verifier
            .authorize(peer("::1"), &bad, PATH, BODY, 1000)
            .is_none());
    }
    assert!(verifier
        .authorize(peer("::1"), &token, PATH, BODY, 1000)
        .is_some());
}

#[test]
fn challenge_response_requires_exact_fields_fixed_byte_arrays_and_bounded_expiry() {
    let response = Challenge {
        incarnation: [1; 16],
        challenge: [2; 16],
        expires_at: 1025,
    };
    let original = serde_json::to_value(response).unwrap();
    for (field, value) in [
        ("incarnation", serde_json::json!(vec![1; 15])),
        ("challenge", serde_json::json!(vec![1; 17])),
        ("challenge", serde_json::json!("unbounded")),
        ("unknown", serde_json::json!(true)),
    ] {
        let mut payload = original.clone();
        payload[field] = value;
        assert!(serde_json::from_value::<Challenge>(payload).is_err());
    }
    for (field, value) in [
        ("incarnation", serde_json::json!(vec![0; 16])),
        ("challenge", serde_json::json!(vec![0; 16])),
        ("expires_at", serde_json::json!(1000)),
        ("expires_at", serde_json::json!(1031)),
        ("expires_at", serde_json::json!(i64::MAX)),
    ] {
        let mut payload = original.clone();
        payload[field] = value;
        assert!(!serde_json::from_value::<Challenge>(payload)
            .unwrap()
            .valid_at(1000));
    }
    assert!(serde_json::from_value::<Challenge>(original)
        .unwrap()
        .valid_at(1000));
}
