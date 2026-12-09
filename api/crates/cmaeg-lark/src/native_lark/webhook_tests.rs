use super::{test_support::*, webhook};
use serde_json::json;

const NOW: i64 = 1_800_000_000;
#[test]
fn encrypted_auth_binds_bytes_timestamp_token_app_and_tenant_before_interpretation() {
    let original = envelope(
        "im.message.receive_v1",
        "event_one",
        json!({"message":{"text":"hello"}}),
    );
    let (body, signature) = signed(&original, NOW);
    let check = |body: &[u8], sig: &str, now| {
        webhook::verify(
            &identity(),
            &credentials(),
            &NOW.to_string(),
            "fixture_nonce",
            sig,
            body,
            now,
        )
    };
    let webhook::Verified::Event(event) = check(&body, &signature, NOW).unwrap() else {
        panic!()
    };
    assert!(event["header"].get("token").is_none());
    let mut corrupted = body.clone();
    corrupted.push(b' ');
    assert!(check(&corrupted, &signature, NOW).is_err());
    assert!(check(&body, &signature, NOW + 301).is_err());
    for sent in [i64::MIN, i64::MAX] {
        let (bytes, signature) = signed(&original, sent);
        assert!(webhook::verify(
            &identity(),
            &credentials(),
            &sent.to_string(),
            "fixture_nonce",
            &signature,
            &bytes,
            NOW,
        )
        .is_err());
    }
    for key in ["app_id", "tenant_key", "token"] {
        let mut wrong = original.clone();
        wrong["header"][key] = "other".into();
        let (b, s) = signed(&wrong, NOW);
        assert!(check(&b, &s, NOW).is_err());
    }
    let challenge = json!({"type":"url_verification","token":credentials().verification_token.as_str(),"challenge":"one-time-value"});
    let (b, s) = signed(&challenge, NOW);
    assert!(
        matches!(check(&b,&s,NOW).unwrap(),webhook::Verified::Challenge(v) if v=="one-time-value")
    );
    assert!(check(br#"{"challenge":"untrusted"}"#, &signature, NOW).is_err());
}

#[test]
fn challenges_require_encryption_and_token_but_not_signature_headers() {
    let challenge = json!({
        "type": "url_verification",
        "token": credentials().verification_token.as_str(),
        "challenge": "challenge_fixture"
    });
    let check = |value: &serde_json::Value| {
        let (body, _) = signed(value, NOW);
        webhook::verify(&identity(), &credentials(), "", "", "", &body, NOW)
    };
    assert!(matches!(
        check(&challenge),
        Ok(webhook::Verified::Challenge(value)) if value == "challenge_fixture"
    ));
    for invalid in [
        json!(""),
        json!("x".repeat(4097)),
        json!("line\nbreak"),
        json!(7),
    ] {
        let mut value = challenge.clone();
        value["challenge"] = invalid;
        assert!(check(&value).is_err());
    }
    let mut wrong_token = challenge;
    wrong_token["token"] = "other-fixture-token".into();
    assert!(check(&wrong_token).is_err());
    let event = envelope("im.message.receive_v1", "event_one", json!({}));
    assert!(check(&event).is_err());
}

#[test]
fn malformed_envelopes_and_ciphertext_are_rejected_without_panicking() {
    let (body, signature) = signed(&envelope("event", "event_one", json!({})), NOW);
    let mut extra_field: serde_json::Value = serde_json::from_slice(&body).unwrap();
    extra_field["extra"] = true.into();
    for body in [
        Vec::new(),
        b"null".to_vec(),
        b"[]".to_vec(),
        b"{}".to_vec(),
        br#"{"encrypt":7}"#.to_vec(),
        br#"{"encrypt":"invalid-base64"}"#.to_vec(),
        br#"{"encrypt":"AA=="}"#.to_vec(),
        serde_json::to_vec(&extra_field).unwrap(),
        vec![b' '; 256 * 1024 + 1],
    ] {
        assert!(webhook::verify(
            &identity(),
            &credentials(),
            &NOW.to_string(),
            "fixture_nonce",
            &signature,
            &body,
            NOW,
        )
        .is_err());
    }
}
