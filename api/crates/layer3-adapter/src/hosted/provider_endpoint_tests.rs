use super::*;

#[test]
fn proxy_prefix_and_configured_schemes_are_preserved() {
    let plain = RuntimeEndpoint::parse(
        "http://provider.example/api",
        "https://runtime.example/proxy/9090",
    )
    .unwrap();
    assert_eq!(
        plain.control().unwrap().as_str(),
        "http://runtime.example/proxy/9090/runtime/control"
    );
    assert_eq!(
        plain.conversation("agent/a").unwrap().as_str(),
        "ws://runtime.example/proxy/9090/runtime/agents/agent%2Fa/conversation"
    );

    let secure = RuntimeEndpoint::parse(
        "https://provider.example",
        "runtime.example:9443/proxy/9090",
    )
    .unwrap();
    let purge = crate::hosted::HostedMutation::PurgeSlot(crate::wire::FencedRequest::new(
        3,
        crate::wire::v4::PurgeAgentSlotPayload {
            rt_op_id: "a".repeat(64),
            slot: crate::AgentSlot::new("agent-1"),
            worktree: None,
        },
    ));
    assert_eq!(
        secure.v4_mutation(&purge).unwrap().as_str(),
        "https://runtime.example:9443/proxy/9090/runtime/agents/agent-1/purge"
    );
    assert_eq!(secure.conversation("agent").unwrap().scheme(), "wss");
    assert_eq!(
        secure.capacity_recovery("agent").unwrap().as_str(),
        "https://runtime.example:9443/proxy/9090/runtime/agents/agent/capacity-recovery"
    );
    assert_eq!(
        secure
            .conversation_for_capacity_recovery("agent", "a".repeat(32).as_str())
            .unwrap()
            .as_str(),
        "wss://runtime.example:9443/proxy/9090/runtime/agents/agent/conversation?capacityRecoveryChallenge=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    );
}

#[test]
fn purge_path_refuses_slots_that_cannot_match_the_supervisor_payload() {
    let endpoint = RuntimeEndpoint::parse("https://provider.example", "runtime.example").unwrap();
    for slot in ["", ".", "..", ".hidden", "agent/a", "agent%2Fa"] {
        let purge = crate::hosted::HostedMutation::PurgeSlot(crate::wire::FencedRequest::new(
            3,
            crate::wire::v4::PurgeAgentSlotPayload {
                rt_op_id: "a".repeat(64),
                slot: crate::AgentSlot::new(slot),
                worktree: None,
            },
        ));
        assert!(endpoint.v4_mutation(&purge).is_err(), "{slot}");
    }
}

#[test]
fn endpoint_authority_and_suffix_injection_is_rejected() {
    for endpoint in [
        "ftp://runtime.example/proxy",
        "http://user@runtime.example/proxy",
        "http://runtime.example/proxy?next=other.example",
        "http://runtime.example/proxy#other",
        "http:/runtime.example/proxy",
        "https:runtime.example/proxy",
        "runtime.example:bad/proxy",
        "runtime.example/proxy\nnext",
        "//runtime.example/proxy",
        "",
    ] {
        assert!(
            RuntimeEndpoint::parse("https://provider.example", endpoint).is_err(),
            "accepted {endpoint:?}"
        );
    }
}

#[test]
fn configured_provider_scheme_is_closed() {
    assert!(RuntimeEndpoint::parse("ftp://provider.example", "runtime.example").is_err());
    assert!(RuntimeEndpoint::parse("provider.example", "runtime.example").is_err());
}
