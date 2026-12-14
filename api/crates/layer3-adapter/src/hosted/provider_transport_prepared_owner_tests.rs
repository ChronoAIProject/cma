use super::*;

#[tokio::test]
async fn v4_prepared_adoption_sends_the_confirmed_sandbox_owner_through_native_transport() {
    use super::super::super::super::super::open::open_fixture;
    use crate::hosted::provider_transport::tests::{json_response, spawn_http};
    use crate::hosted::with_acknowledged_sandbox_owner;
    use crate::owner_control::{OwnerControlRoute, OwnerControlRouter};
    use crate::owner_protocol::{
        SandboxOwnerAcknowledgement, SandboxTransportOwner, OWNER_HEADER, OWNER_PROTOCOL_VERSION,
        SANDBOX_OWNER_HEADER,
    };
    use crate::wire::{v4::*, FencedReceipt, FencedRequest, ResponseFrame};
    use crate::RuntimeHandle;

    // Install the same routing interface as production. This router implements
    // only the older control protocol, like the Agent relay.
    struct AgentRelay;
    #[async_trait::async_trait]
    impl OwnerControlRouter for AgentRelay {
        async fn route(
            &self,
            _: &str,
            _: &RuntimeHandle,
            _: &RequestFrame,
        ) -> Option<crate::Result<ResponseFrame>> {
            panic!("prepared adoption used the Agent relay")
        }
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut fixture = Fixture::start(
        Mode::Forward(listener.local_addr().unwrap()),
        NativeRuntimeTransport::KubernetesPortforward,
    )
    .await;
    let route = OwnerControlRoute::new("native");
    let relay: Arc<dyn OwnerControlRouter> = Arc::new(AgentRelay);
    route.install(relay.clone());
    Arc::get_mut(&mut fixture.transport).unwrap().owner_router = Some(route);

    let RuntimeDiscovery::AgentSandbox(client) = &fixture.transport.client else {
        panic!("expected native discovery");
    };
    let adapter = CodexAdapter::with_backend(
        AgentSandboxBackend::new(client.as_ref().clone(), fixture.transport.clone()),
        CodexSandboxSpec::default(),
    );
    let handle = handle();
    let (open, opened) = open_fixture();
    let mut provenance = open.provenance.unwrap();
    provenance.runtime.home_identity = "a".repeat(43);
    let spec = SandboxSpec {
        sandbox_id: provenance.runtime.sandbox_id.clone(),
        ..SandboxSpec::default()
    };
    let digest = adapter
        .hosted()
        .bind_bootstrap_fixture(&handle, &spec, provenance.runtime.generation)
        .await
        .unwrap();
    fixture
        .transport
        .bind_native_runtime(&handle, &spec.sandbox_id, &digest)
        .await
        .unwrap();
    let token = fixture.endpoint().await.control_token().unwrap().to_owned();

    let acknowledgement = SandboxOwnerAcknowledgement {
        owner: SandboxTransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            runtime: provenance.runtime.clone(),
            instance_id: "fixture-manager".into(),
            epoch: 4,
        },
    };
    let prepare = FencedRequest::new_v4(
        9,
        PrepareAgentResourcesPayload {
            rt_op_id: open.request.rt_op_id,
            credential: CredentialPlan {
                github_public_only: false,
                value: crate::RuntimeCredential::new("fixture"),
                custody_generation: Some(1),
                github_route: None,
            },
            resources: open.request.resources,
            conversation_id: opened.receipt.conversation_id.clone(),
            launch: open.request.launch,
        },
        provenance,
    );
    let mut resources = opened.receipt.resources;
    resources.worktree_path = "/home/cma/workspace/.worktrees/worktree".into();
    resources.home = "/home/cma/.cma/agents/agent-1/home".into();
    let receipt = FencedReceipt::new(
        9,
        PrepareAgentResourcesReceipt {
            rt_op_id: prepare.request.rt_op_id.clone(),
            resources,
            conversation_id: opened.receipt.conversation_id,
            output_stream_id: uuid::Uuid::from_u128(1),
        },
    );
    let server = spawn_http(
        listener,
        json_response(&ControlResponse::PrepareAgentResources(receipt.clone())),
    );

    let actual = with_acknowledged_sandbox_owner(
        &handle,
        &acknowledgement,
        adapter.prepare_agent_resources(&handle, &prepare),
    )
    .await
    .unwrap();
    assert_eq!(actual, receipt);
    let packet = request_text(server.await.unwrap());
    let (header, body) = packet.split_once("\r\n\r\n").unwrap();
    let mut lines = header.lines();
    assert_eq!(lines.next().unwrap(), "POST /runtime/control HTTP/1.1");
    let headers: BTreeMap<_, _> = lines
        .map(|line| {
            let (name, value) = line.split_once(':').unwrap();
            (name.to_ascii_lowercase(), value.trim())
        })
        .collect();
    assert!(headers["x-cma-runtime-token"] == token);
    assert!(!headers.contains_key(OWNER_HEADER));
    assert_eq!(
        SandboxTransportOwner::from_header(headers[SANDBOX_OWNER_HEADER]).unwrap(),
        acknowledgement.owner
    );
    assert_eq!(
        serde_json::from_str::<ControlRequest>(body).unwrap(),
        ControlRequest::PrepareAgentResources(Box::new(prepare))
    );
}
