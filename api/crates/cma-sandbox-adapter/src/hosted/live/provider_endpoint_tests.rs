use super::*;
use crate::hosted::live::HostedMutation;
use crate::wire::v4::{MutationProvenance, PurgeAgentSlotPayload, RuntimeIdentity};
use crate::wire::FencedRequest;

#[path = "v4_wire_tests.rs"]
mod v4_wire;

#[test]
fn v4_open_notice_client_path_matches_literal_and_constant() {
    let endpoint = RuntimeEndpoint::parse("https://provider.example", "runtime.example").unwrap();
    let url = endpoint.open_notice().unwrap();
    assert_eq!(url.path(), "/runtime/agents/open-notice");
    assert_eq!(url.path(), crate::wire::v4::OPEN_AGENT_NOTICE_PATH);
}

#[test]
fn v4_segment_paths_match_literals() {
    use crate::owner_protocol::OwnershipPhase;

    let endpoint = RuntimeEndpoint::parse("https://provider.example", "runtime.example").unwrap();
    let agent = "agent-1";
    for (url, literal) in [
        (endpoint.control(), "/runtime/control"),
        (endpoint.readiness(), "/readyz"),
        (endpoint.desktop(), "/runtime/desktop"),
        (
            endpoint.conversation(agent),
            "/runtime/agents/agent-1/conversation",
        ),
        (endpoint.history(agent), "/runtime/agents/agent-1/history"),
        (
            endpoint.capacity_recovery(agent),
            "/runtime/agents/agent-1/capacity-recovery",
        ),
        (
            endpoint.stale_turn(agent, "decline"),
            "/runtime/agents/agent-1/stale-turn/decline",
        ),
        (
            endpoint.stale_turn(agent, "stop"),
            "/runtime/agents/agent-1/stale-turn/stop",
        ),
        (
            endpoint.stale_turn(agent, "observe"),
            "/runtime/agents/agent-1/stale-turn/observe",
        ),
        (
            endpoint.ownership(agent, OwnershipPhase::Challenge.as_str()),
            "/runtime/agents/agent-1/manager-ownership/challenge",
        ),
        (
            endpoint.ownership(agent, OwnershipPhase::Confirm.as_str()),
            "/runtime/agents/agent-1/manager-ownership/confirm",
        ),
        (
            endpoint.ownership(agent, OwnershipPhase::Revoke.as_str()),
            "/runtime/agents/agent-1/manager-ownership/revoke",
        ),
        (
            endpoint.desktop_ownership("challenge"),
            "/runtime/desktop/ownership/challenge",
        ),
        (
            endpoint.desktop_ownership("confirm"),
            "/runtime/desktop/ownership/confirm",
        ),
        (
            endpoint.desktop_ownership("revoke"),
            "/runtime/desktop/ownership/revoke",
        ),
    ] {
        assert_eq!(url.unwrap().path(), literal);
    }
}

fn purge_mutation(slot: &str) -> HostedMutation {
    HostedMutation::PurgeSlot(FencedRequest::new_v4(
        3,
        PurgeAgentSlotPayload {
            rt_op_id: "a".repeat(64),
            slot: crate::AgentSlot::new(slot),
            worktree: None,
        },
        MutationProvenance {
            originating_fence: 3,
            runtime: RuntimeIdentity {
                sandbox_id: "fixture-sandbox".into(),
                generation: 1,
                home_identity: "b".repeat(43),
                boot_id: "c".repeat(32),
            },
            workspace_id: None,
        },
    ))
}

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
    let purge = purge_mutation("agent-1");
    assert_eq!(
        plain.v4_mutation(&purge).unwrap().as_str(),
        "http://runtime.example/proxy/9090/runtime/agents/agent-1/purge"
    );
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
        let purge = purge_mutation(slot);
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
    let identity = crate::hosted::live::HostedAttachmentIdentity {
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
    use crate::hosted::live::hosted_control_transport::validated_retained_boundary;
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
    assert!(
        validated_retained_boundary(&declaration(&serde_json::json!({})), Some(stream)).is_err()
    );
}

#[test]
fn native_receiver_prefers_converted_binding_and_preserves_direct_fallback() {
    let direct = crate::RuntimeHandle::new("direct");
    let native = crate::RuntimeHandle::new("native");
    let mut pod = crate::agent_sandbox::native::PodBinding {
        sandbox_name: "sandbox".into(),
        sandbox_uid: "sandbox-uid".into(),
        pod_name: "pod".into(),
        pod_uid: "direct-uid".into(),
        pod_ip: "127.0.0.1".parse().unwrap(),
        runtime_generation: None,
        runtime_container_id: Some("container".into()),
        runtime_restart_count: Some(0),
    };
    let endpoint = RuntimeEndpoint::parse("http://provider.example", "runtime.example")
        .unwrap()
        .with_direct_receiver(&direct, &pod);
    pod.pod_uid = "native-uid".into();
    let (handle, observed) = endpoint.clone().with_native_binding(native.clone(), pod.clone())
        .retirement_receiver().unwrap();
    assert_eq!((handle, observed.uid.as_str()), (native.clone(), "native-uid"));
    pod.runtime_container_id = None;
    let (handle, observed) = endpoint.with_native_binding(native, pod).retirement_receiver().unwrap();
    assert_eq!((handle, observed.uid.as_str()), (direct, "direct-uid"));
}

#[tokio::test]
async fn actual_attachment_and_mutation_home_scopes_are_isolated() {
    use crate::hosted::live::hosted_control_transport::{
        current_attachment_identity, current_mutation_home, observe_attachment_stream,
        pin_attachment_stream, with_hosted_attachment_identity, with_mutation_home,
    };
    let runtime = crate::RuntimeHandle::new("held");
    let other = crate::RuntimeHandle::new("other");
    let stream = uuid::Uuid::from_u128(7);
    let identity = crate::hosted::live::HostedAttachmentIdentity {
        runtime: runtime.clone(), slot: crate::AgentSlot::new("agent"), authority_fence: 1,
        boot_id: "boot".into(), rt_op_id: "operation".into(),
        conversation_id: crate::ConversationId::new("conversation"), stream_id: Some(stream),
    };
    let pin = std::sync::Arc::new(std::sync::OnceLock::new());
    assert_eq!(current_attachment_identity(), None);
    with_mutation_home(&runtime, "/held", async {
        assert_eq!(current_mutation_home(&runtime).as_deref(), Some("/held"));
        assert_eq!(current_mutation_home(&other), None);
        with_hosted_attachment_identity(identity.clone(), async {
            assert_eq!(current_attachment_identity().as_ref(), Some(&identity));
            pin_attachment_stream(stream).unwrap();
        }).await;
        observe_attachment_stream(identity.clone(), pin.clone(), async {
            assert_eq!(current_attachment_identity().as_ref(), Some(&identity));
            pin_attachment_stream(stream).unwrap();
            assert!(pin_attachment_stream(uuid::Uuid::from_u128(8)).is_err());
        }).await;
        assert_eq!(pin.get().copied(), Some(stream));
    }).await;
    assert_eq!(current_attachment_identity(), None);
    assert_eq!(current_mutation_home(&runtime), None);
}
