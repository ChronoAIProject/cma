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

#[test]
fn conversation_for_receipt_encodes_the_exact_identity_and_stream() {
    let endpoint = RuntimeEndpoint::parse(
        "https://provider.example",
        "runtime.example:9443/proxy/9090",
    )
    .unwrap();
    let identity = crate::hosted::HostedAttachmentIdentity {
        runtime: crate::RuntimeHandle::new("runtime"),
        slot: crate::AgentSlot::new("agent"),
        authority_fence: 7,
        boot_id: "a".repeat(32),
        rt_op_id: "b".repeat(64),
        conversation_id: crate::ConversationId::new("retained?streamId=other&additional=1"),
        stream_id: Some(uuid::Uuid::from_u128(1)),
    };

    let url = endpoint.conversation_for_receipt(&identity).unwrap();
    assert_eq!(url.scheme(), "wss");
    assert_eq!(url.path(), "/proxy/9090/runtime/agents/agent/conversation");
    let expected = [
        ("bootId", identity.boot_id),
        ("rtOpId", identity.rt_op_id),
        ("conversationId", identity.conversation_id.0.to_string()),
        ("streamId", identity.stream_id.unwrap().to_string()),
    ];
    assert_eq!(
        url.query_pairs()
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect::<Vec<_>>(),
        expected.map(|(key, value)| (key.to_owned(), value))
    );
}

#[test]
fn ready_retained_boundary_checks_the_pinned_stream_and_contiguous_cursor() {
    use crate::hosted::hosted_control_transport::validated_retained_boundary;
    use tokio_tungstenite::tungstenite::Message;

    let stream = uuid::Uuid::from_u128(1);
    let mut ready = serde_json::json!({
        "reattachedOutput": {
            "boundary": {
                "stream_id": stream,
                "acknowledged_through": 2,
                "first_retained": 3,
                "observed_through": 3,
            },
            "acknowledgedPayloadSha256": "b".repeat(64),
        }
    });
    let declaration = |value: &serde_json::Value| Message::Text(value.to_string());
    assert_eq!(
        validated_retained_boundary(&declaration(&ready), Some(stream)).unwrap(),
        (stream, 3)
    );
    assert!(
        validated_retained_boundary(&declaration(&ready), Some(uuid::Uuid::from_u128(2))).is_err()
    );
    ready["reattachedOutput"]["boundary"]["first_retained"] = 4.into();
    assert!(validated_retained_boundary(&declaration(&ready), Some(stream)).is_err());
    ready["reattachedOutput"]["boundary"]["first_retained"] = 3.into();
    ready["reattachedOutput"]["acknowledgedPayloadSha256"] = serde_json::Value::Null;
    assert!(validated_retained_boundary(&declaration(&ready), Some(stream)).is_err());
}

#[test]
fn first_retained_output_must_match_ready() {
    use crate::hosted::hosted_control_transport::check_first_retained_frame;

    let mut frame = vec![0x04];
    frame.extend_from_slice(uuid::Uuid::from_u128(1).as_bytes());
    frame.extend_from_slice(&3u64.to_be_bytes());

    assert!(check_first_retained_frame(&frame, Some(3)).is_ok());
    assert!(check_first_retained_frame(&frame, Some(2)).is_err());
    assert!(check_first_retained_frame(&frame[..24], Some(3)).is_err());
    assert!(check_first_retained_frame(&frame, None).is_err());
}
