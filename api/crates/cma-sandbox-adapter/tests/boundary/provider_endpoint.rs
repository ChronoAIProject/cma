use cma_runtime_wire::{runtime::RuntimeHandle, runtime_failure::WireValueError};
use cma_sandbox_adapter::hosted_provider_endpoint::RuntimeEndpoint;
use cma_sandbox_adapter::hosted_provider_endpoint_policy::{
    ascii_http_prefix, ProviderMutationRoute,
};
use cma_sandbox_contract::agent_sandbox::model_pod_binding::PodBinding;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Receiver(String);

impl TryFrom<&PodBinding> for Receiver {
    type Error = ();

    fn try_from(binding: &PodBinding) -> Result<Self, Self::Error> {
        binding
            .runtime_container_id
            .as_ref()
            .map(|_| Self(binding.pod_uid.clone()))
            .ok_or(())
    }
}

type Endpoint = RuntimeEndpoint<Receiver, WireValueError>;

#[test]
fn proxy_preserves_scheme_and_rejects_authority_suffixes() {
    assert!(ascii_http_prefix(b"HTTP:x", b"http:"));
    assert!(!ascii_http_prefix(b"HTTX:x", b"http:"));
    for (configured, ordinary, websocket) in [("http", "http", "ws"), ("https", "https", "wss")] {
        let provider = format!("{configured}://provider.example/api");
        let endpoint = Endpoint::parse(&provider, "HtTpS://runtime.example/proxy/9090").unwrap();
        assert_eq!(
            endpoint.control().unwrap().as_str(),
            format!("{ordinary}://runtime.example/proxy/9090/runtime/control")
        );
        let conversation = endpoint
            .conversation_for_receipt(
                "a/b",
                "boot",
                "operation",
                "c?d",
                Some(uuid::Uuid::from_u128(1)),
            )
            .unwrap();
        assert_eq!(conversation.scheme(), websocket);
        assert_eq!(
            conversation.path(),
            "/proxy/9090/runtime/agents/a%2Fb/conversation"
        );
        assert_eq!(conversation.query_pairs().count(), 4);
        let recovery = endpoint
            .conversation_for_capacity_recovery("a/b", "challenge?value")
            .unwrap();
        assert_eq!(
            recovery.query_pairs().collect::<Vec<_>>(),
            vec![("capacityRecoveryChallenge".into(), "challenge?value".into())]
        );
        for refused in [
            "http:runtime.example",
            "https:/runtime.example",
            "ftp://runtime.example",
            "//runtime.example",
            "runtime.example/a\u{2003}b",
            "http://user@runtime.example",
            "http://:pw@runtime.example",
            "runtime.example?query=1",
            "runtime.example#anchor",
        ] {
            assert!(
                Endpoint::parse(&provider, refused).is_err(),
                "accepted {refused}"
            );
        }
    }
    assert!(Endpoint::parse("ftp://provider.example", "runtime.example").is_err());
}

#[test]
fn mutation_path_keeps_lane_and_exact_slot() {
    use cma_runtime_wire::wire::v4;
    use ProviderMutationRoute::*;
    let endpoint = Endpoint::parse("https://provider.example", "runtime.example").unwrap();
    assert!(!endpoint.expects_mutation_response());
    assert!(!endpoint.requires_slot_binding());
    for (route, path) in [
        (Bootstrap, v4::BOOTSTRAP_RUNTIME_PATH),
        (BootstrapPrepared, v4::BOOTSTRAP_PREPARED_RUNTIME_PATH),
        (InitializeWorkspace, v4::INITIALIZE_WORKSPACE_PATH),
        (RemoveWorkspace, v4::REMOVE_WORKSPACE_PATH),
        (OpenComplete, v4::OPEN_AGENT_COMPLETE_PATH),
        (PurgeSlot("agent-1"), "/runtime/agents/agent-1/purge"),
        (RestoreAndReopen, v4::RESTORE_AND_REOPEN_BATCH_PATH),
        (PrepareResources, "/runtime/control"),
        (Restart, "/runtime/control"),
        (Stop, "/runtime/control"),
        (InstallSkill, "/runtime/control"),
        (RotateCredential, "/runtime/control"),
    ] {
        let mutation = endpoint.clone().for_mutation(Some(route));
        assert!(mutation.expects_mutation_response());
        assert_eq!(
            mutation.requires_slot_binding(),
            matches!(route, Stop | PurgeSlot(_))
        );
        assert_eq!(mutation.v4_mutation(route).unwrap().path(), path);
    }
    assert!(endpoint
        .clone()
        .for_mutation(None)
        .expects_mutation_response());
    assert!(endpoint.v4_mutation(PurgeSlot("agent/b")).is_err());
}

#[test]
fn native_receiver_prefers_converted_binding_and_preserves_direct_fallback() {
    let runtime = RuntimeHandle::new("direct");
    let native = RuntimeHandle::new("native");
    let mut pod = PodBinding {
        sandbox_name: "sandbox".into(),
        sandbox_uid: "sandbox-uid".into(),
        pod_name: "pod".into(),
        pod_uid: "direct-uid".into(),
        pod_ip: "127.0.0.1".parse().unwrap(),
        runtime_generation: None,
        runtime_container_id: Some("container".into()),
        runtime_restart_count: Some(0),
    };
    let endpoint = Endpoint::parse("http://provider.example", "runtime.example")
        .unwrap()
        .with_direct_receiver(&runtime, &pod);
    pod.pod_uid = "native-uid".into();
    let with_native = endpoint
        .clone()
        .with_native_binding(native.clone(), pod.clone());
    assert_eq!(
        with_native.retirement_receiver(),
        Some((native.clone(), Receiver("native-uid".into())))
    );
    pod.runtime_container_id = None;
    assert_eq!(
        endpoint
            .with_native_binding(native, pod)
            .retirement_receiver(),
        Some((runtime, Receiver("direct-uid".into())))
    );
}

#[test]
fn only_workspace_removal_has_the_attempt_audit() {
    use cma_sandbox_adapter::hosted_provider_endpoint_policy::{workspace_removal_audit, ProviderMutationRoute::*};
    assert!(workspace_removal_audit(RemoveWorkspace));
    for other in [Bootstrap, BootstrapPrepared, InitializeWorkspace, OpenComplete, PurgeSlot("agent"), RestoreAndReopen, PrepareResources, Restart, Stop, InstallSkill, RotateCredential] {
        assert!(!workspace_removal_audit(other));
    }
}
