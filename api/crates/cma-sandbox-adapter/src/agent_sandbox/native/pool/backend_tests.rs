use super::{
    fixture::{Fixture, State},
    home_tests::{adopted, assigned, MEMBER, VOLUME},
    runtime_tests::{client, request},
};
use crate::{
    hosted::{AgentSandboxBackend, HostedBackend, HostedControlTransport},
    *,
};
use cma_runtime_wire::{
    prepared_agent_status::PreparedAgentStatusRequest,
    runtime_status::{RuntimeStatus, RuntimeStatusRequest},
    wire::{RequestFrame, ResponseFrame},
    AgentSlot, ConversationId,
};
use cma_sandbox_contract::{
    error::{RuntimeStartupFailure, RuntimeStartupFailureClass},
    inspection_admission::InspectionAdmission,
    runtime::SandboxCapacity,
};
use std::sync::{Arc, Mutex};

type RuntimeInspection = cma_sandbox_contract::runtime::RuntimeInspection<RuntimeHandle, RuntimeStatus>;
type RuntimeObservation = cma_sandbox_contract::runtime::RuntimeObservation<RuntimeHandle>;

#[path = "backend_assignment_cache_tests.rs"]
mod assignment_cache;

struct Transport {
    state: Arc<Mutex<State>>,
    binds: Mutex<Vec<RuntimeHandle>>,
    native_digests: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl HostedControlTransport for Transport {
    async fn bind_runtime(&self, handle: &RuntimeHandle, sandbox: &str) -> Result<()> {
        assert_eq!(sandbox, "sbx_one");
        assert!(
            !self.state.lock().unwrap().assignments.is_empty(),
            "assignment precedes transport binding"
        );
        self.binds.lock().unwrap().push(handle.clone());
        Ok(())
    }
    async fn bind_native_runtime(
        &self,
        handle: &RuntimeHandle,
        sandbox: &str,
        request_sha256: &str,
    ) -> Result<()> {
        self.native_digests
            .lock()
            .unwrap()
            .push(request_sha256.into());
        self.bind_runtime(handle, sandbox).await
    }
    async fn exchange(&self, _: &RuntimeHandle, _: RequestFrame) -> Result<ResponseFrame> {
        panic!("no control before assignment");
    }
    async fn exchange_mutation(
        &self,
        _: &RuntimeHandle,
        _: &crate::hosted_control_values::HostedMutation,
    ) -> crate::Result<crate::hosted_control_values::HostedMutationReceipt> {
        panic!("no Agent admission in provider test");
    }
    async fn retire(&self, _: &RuntimeHandle) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn production_backend_assigns_original_warm_pod_before_binding_and_replays_after_restart() {
    let fixture = Fixture::new().await;
    let claim = assigned(&fixture).await;
    let home = adopted(&fixture, &claim).await;
    let request = request(&home, 1);
    {
        let mut state = fixture.state.lock().unwrap();
        state.rows.insert("/api/v1/namespaces/cma-test/pods/warm-member".into(), serde_json::json!({"apiVersion":"v1","kind":"Pod",
            "metadata":{"name":"warm-member","namespace":"cma-test","uid":"original-pod",
                "labels":{"cma/control-plane":"cma-test",super::super::pods::TRACKING_LABEL:super::super::pods::name_hash("warm-member")},
                "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":"warm-member","uid":"member-uid","controller":true}]},
            "status":{"phase":"Running","podIP":"10.0.0.7","conditions":[{"type":"Ready","status":"True"}]}}));
        state.fail_exec = true;
    }
    let transport = Arc::new(Transport {
        state: fixture.state.clone(),
        binds: Mutex::new(vec![]),
        native_digests: Mutex::new(vec![]),
    });
    let backend = || AgentSandboxBackend::new(client(&fixture, true), transport.clone());
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        backend().provision(request.clone()),
    )
    .await
    .unwrap();
    assert!(result.is_err());
    assert!(transport.binds.lock().unwrap().is_empty());
    fixture.state.lock().unwrap().fail_exec = false;
    let handle = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        backend().provision(request.clone()),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(handle.as_str(), "agent-sandbox:warm-member:member-uid");
    assert_eq!(
        backend()
            .adopt(&handle, &request)
            .await
            .unwrap()
            .unwrap()
            .handle,
        handle
    );
    assert_eq!(transport.binds.lock().unwrap().len(), 2);
    let pod_path = "/api/v1/namespaces/cma-test/pods/warm-member";
    let mut restarted_pod = fixture.state.lock().unwrap().rows.remove(pod_path).unwrap();
    backend().suspend(&handle, &request).await.unwrap();
    let next = super::runtime_tests::request(&home, 2);
    // Model a controller-observed restart before replaying the backend's lost
    // resume acknowledgement. The new process still starts in assignment mode.
    client(&fixture, true)
        .resume(&handle, &request, &next)
        .await
        .unwrap();
    {
        let mut state = fixture.state.lock().unwrap();
        restarted_pod["metadata"]["uid"] = serde_json::json!("restarted-pod");
        state.rows.insert(pod_path.into(), restarted_pod);
        let member = state.rows.get_mut(MEMBER).unwrap();
        member["status"]["conditions"][0]["observedGeneration"] =
            member["metadata"]["generation"].clone();
    }
    backend().resume(&handle, &request, &next).await.unwrap();
    assert_eq!(transport.binds.lock().unwrap().len(), 3);
    let state = fixture.state.lock().unwrap();
    assert_eq!(state.assignments.len(), 4);
    assert!(state.assignments[..3]
        .windows(2)
        .all(|pair| pair[0] == pair[1]));
    assert_eq!(state.assignments[0].pod_uid, "original-pod");
    let mut expected = request.env.clone();
    expected.insert(
        "CHRONO_RUNTIME_CONTROL_TOKEN".into(),
        client(&fixture, true).control_token("warm-member"),
    );
    assert_eq!(state.assignments[0].environment, expected);
    assert_eq!(state.assignments[3].pod_uid, "restarted-pod");
    assert_eq!(
        state.assignments[3].environment["CHRONO_RUNTIME_GENERATION"],
        "2"
    );
    assert_eq!(
        state.assignments[3].environment["CHRONO_RUNTIME_HOME_IDENTITY"],
        home.identity().unwrap()
    );
    assert_eq!(state.rows[VOLUME]["metadata"]["uid"], "pvc-uid");
    assert_eq!(
        state.rows[MEMBER]["spec"]["podTemplate"]["spec"]["containers"][0]["command"][1],
        "--wait-for-assignment"
    );
}

#[tokio::test]
async fn prepared_status_requires_assignment_even_without_native_home_annotation() {
    let fixture = Fixture::new().await;
    assigned(&fixture).await;
    fixture.state.lock().unwrap().rows.get_mut(MEMBER).unwrap()["metadata"]["labels"]
        [crate::agent_sandbox::native::OWNER_LABEL] = serde_json::json!(fixture.client.config.deployment);
    let handle = RuntimeHandle::new("agent-sandbox:warm-member:member-uid");
    let client = client(&fixture, false);
    let member = client.get(&handle).await.unwrap().unwrap();
    assert!(!kube::ResourceExt::annotations(&member)
        .contains_key(crate::agent_sandbox::native::NATIVE_HOME_ANNOTATION));
    let transport = Arc::new(Transport {
        state: fixture.state.clone(),
        binds: Mutex::new(vec![]),
        native_digests: Mutex::new(vec![]),
    });
    let backend = AgentSandboxBackend::new(client, transport);
    let frame = RequestFrame::PreparedAgentStatus(PreparedAgentStatusRequest {
        sandbox_id: "sbx_one".into(),
        generation: 1,
        home_identity: "a".repeat(43),
        boot_id: "b".repeat(32),
        workspace_id: "workspace-1".into(),
        slot: AgentSlot("agent-1".into()),
        open_rt_op_id: "c".repeat(64),
        conversation_id: ConversationId::new("conversation-1"),
        authority_fence: 1,
    });
    // Transport::exchange panics if a frame is sent without assignment.
    assert!(matches!(
        backend.exchange(&handle, frame).await,
        Err(AdapterError::Unavailable(message))
            if message == "native status requires a fresh acknowledged assignment"
    ));
}

#[tokio::test]
async fn zero_list_backend_observes_bound_runtime_by_named_get_without_sandbox_list() {
    let fixture = Fixture::new().await;
    let claim = assigned(&fixture).await;
    let home = adopted(&fixture, &claim).await;
    let handle = client(&fixture, false)
        .admit_pool_runtime(&claim, &home, &request(&home, 1))
        .await
        .unwrap();
    fixture.state.lock().unwrap().calls.clear();
    fixture.reject_forbidden_lists();

    let transport = Arc::new(Transport {
        state: fixture.state.clone(),
        binds: Mutex::new(vec![]),
        native_digests: Mutex::new(vec![]),
    });
    let backend =
        AgentSandboxBackend::new(client(&fixture, false).with_zero_list_mode(true), transport);

    // Fleet Sandbox LIST must fail closed with 0 API calls.
    assert!(matches!(
        backend.inventory().await,
        Err(AdapterError::Unavailable(_))
    ));
    assert!(fixture.state.lock().unwrap().calls.is_empty());

    // Exact bound runtime observation uses named GET /sandboxes/warm-member.
    let observed = backend.observe_runtime(&handle).await.unwrap().unwrap();
    assert_eq!(observed.handle, handle);
    assert_eq!(observed.sandbox_id, "sbx_one");
    assert_eq!(observed.generation, 1);

    // UID mismatch is rejected fail-closed without issuing a LIST.
    let wrong_uid = RuntimeHandle::new("agent-sandbox:warm-member:other-uid");
    assert!(matches!(
        backend.observe_runtime(&wrong_uid).await,
        Err(AdapterError::Rejected(_))
    ));

    // Absent Sandbox returns Ok(None) via named GET.
    fixture.state.lock().unwrap().rows.remove(MEMBER);
    assert!(backend.observe_runtime(&handle).await.unwrap().is_none());

    let calls = fixture.state.lock().unwrap().calls.clone();
    assert_eq!(
        calls
            .iter()
            .map(|(call, _)| call.as_str())
            .collect::<Vec<_>>(),
        vec![
            "GET /apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes/warm-member",
            "GET /apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes/warm-member",
            "GET /apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes/warm-member",
        ]
    );
}
