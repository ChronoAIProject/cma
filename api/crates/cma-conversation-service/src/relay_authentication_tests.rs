use super::*;

struct FixtureHost;

impl RelayAuthenticationHost for FixtureHost {
    fn request_id(headers: &HeaderMap) -> Option<&str> {
        assert!(!headers.contains_key(REQUEST_ID));
        None
    }

    fn settings_patch(path: &str, _: &Method) -> bool {
        assert_eq!(path, "/internal/relay/v1/poke");
        false
    }
}

type Authentication = super::Authentication<FixtureHost>;

fn owner() -> OwnershipToken {
    OwnershipToken {
        agent_id: layer2_core::AgentId("agt-signing".into()),
        instance_id: "instance-receiver".into(),
        epoch: 3,
        protocol: layer2_core::agent_ownership::PROTOCOL_VERSION,
    }
}

#[test]
fn poke_signature_binds_freshness_method_path_and_exact_body() {
    let sender = Authentication::new(hmac::Key::new(
        hmac::HMAC_SHA256,
        b"synthetic-poke-signing-key",
    ));
    let receiver = sender.isolated();
    let target = OwnershipToken {
        agent_id: layer2_core::AgentId("relay-poke-v1".into()),
        epoch: 0,
        ..owner()
    };
    let uri = Uri::from_static("/internal/relay/v1/poke");
    let body = br#"{"shard_id":17}"#;
    let expired = Proof {
        until: now().unwrap(),
        ..Proof::new("instance-sender", &target, "expired-fixture".into()).unwrap()
    };
    let expired = sender
        .attach_proof(expired, &Method::POST, &uri, HeaderMap::new(), body)
        .unwrap();
    assert!(receiver
        .verify(
            expired[PROOF].to_str().unwrap(),
            &Method::POST,
            &uri,
            &expired,
            body
        )
        .is_err());

    let signed = sender
        .signed_headers(
            "instance-sender",
            &target,
            &Method::POST,
            &uri,
            HeaderMap::new(),
            body,
        )
        .unwrap();
    let signature = signed[PROOF].to_str().unwrap();
    assert!(receiver
        .verify(signature, &Method::GET, &uri, &signed, body)
        .is_err());
    let wrong_uri = Uri::from_static("/internal/relay/v1/other");
    assert!(receiver
        .verify(signature, &Method::POST, &wrong_uri, &signed, body)
        .is_err());
    assert!(receiver
        .verify(signature, &Method::POST, &uri, &signed, b"{}")
        .is_err());
    let verified = receiver
        .verify(signature, &Method::POST, &uri, &signed, body)
        .unwrap();
    assert_eq!(verified.owner, target);
    assert!(receiver
        .verify(signature, &Method::POST, &uri, &signed, body)
        .is_err());
}
