use cma_runtime_wire::runtime::RuntimeCredential;
use cma_sandbox_adapter::hosted_provider_relay::{provider_tool_relay, same_provider_relay};
use cma_sandbox_adapter::provider_relay_policy::provider_relay_envelope;

#[test]
fn relay_preserves_the_original_origin_and_endpoint() {
    let envelope = format!("cma_pt_hold_{}", "0a".repeat(32));
    let wrong_scope = format!("cma_pt_other_{}", "0a".repeat(32));
    for (origin, value, expected) in [
        ("https://fixture.example.test", envelope.as_str(), true),
        ("https://fixture.example.test", wrong_scope.as_str(), false),
        ("http://fixture.example.test", envelope.as_str(), false),
        ("http://fixture.example.test", wrong_scope.as_str(), false),
    ] {
        assert_eq!(
            provider_tool_relay(origin, RuntimeCredential::new(value), "hold").is_some(),
            expected,
        );
    }
    for origin in [
        "https://fixture.example.test",
        "https://fixture.example.test/",
        "HTTPS://FIXTURE.example.test:443/",
    ] {
        let relay = provider_tool_relay(origin, RuntimeCredential::new(&envelope), "hold").unwrap();
        assert_eq!(relay.origin, "https://fixture.example.test/");
        assert_eq!(
            relay.endpoint,
            "https://fixture.example.test/api/v1/provider-tools"
        );
        assert_eq!(relay.credential.expose(), envelope);
    }
    for origin in [
        "not an origin",
        "http://fixture.example.test/",
        "mailto:agent@example.test",
        "https://fixture@example.test/",
        "https://fixture:synthetic@example.test/",
        "https://fixture.example.test/relative",
        "https://fixture.example.test/?",
        "https://fixture.example.test/#",
    ] {
        assert!(provider_tool_relay(origin, RuntimeCredential::new(&envelope), "hold").is_none());
    }
}

#[test]
fn relay_envelope_accepts_only_the_original_scope_and_lowercase_spelling() {
    let good = "0123456789abcdef".repeat(4);
    let exact = format!("cma_pt_hold_{good}");
    assert!(provider_relay_envelope(exact.as_bytes(), b"hold"));
    assert!(provider_relay_envelope(
        format!("cma_pt__{good}").as_bytes(),
        b""
    ));
    for changed in [
        format!("cma_at_hold_{good}"),
        format!("cma_pt_other_{good}"),
        format!("cma_pt_ho_ld_{good}"),
        format!("cma_pt_hold_{}", &good[..63]),
        format!("cma_pt_hold_{good}a"),
        format!("cma_pt_hold_{}F", &good[..63]),
        format!("cma_pt_hold_{}g", &good[..63]),
        format!("cma_pt_hold_{}_extra", &good[..63]),
        format!("cma_pt_hold{good}"),
    ] {
        assert!(!provider_relay_envelope(changed.as_bytes(), b"hold"));
        assert!(provider_tool_relay(
            "https://fixture.example.test",
            RuntimeCredential::new(changed),
            "hold",
        )
        .is_none());
    }
    assert!(!provider_relay_envelope(
        format!("cma_pt_ho_ld_{good}").as_bytes(),
        b"ho_ld"
    ));
}

#[test]
fn relay_identity_includes_every_retained_transport_field() {
    let exact = provider_tool_relay(
        "https://fixture.example.test",
        RuntimeCredential::new(format!("cma_pt_hold_{}", "a".repeat(64))),
        "hold",
    )
    .unwrap();
    assert!(same_provider_relay(None, None));
    assert!(!same_provider_relay(None, Some(&exact)));
    assert!(!same_provider_relay(Some(&exact), None));
    assert!(same_provider_relay(Some(&exact), Some(&exact.clone())));
    let mut changed = exact.clone();
    changed.origin.push('x');
    assert!(!same_provider_relay(Some(&exact), Some(&changed)));
    changed = exact.clone();
    changed.endpoint.push('x');
    assert!(!same_provider_relay(Some(&exact), Some(&changed)));
    changed = exact.clone();
    changed.credential = RuntimeCredential::new("different-synthetic-value");
    assert!(!same_provider_relay(Some(&exact), Some(&changed)));
}
