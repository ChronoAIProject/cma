use super::*;
use crate::hosted::live::memory::lifecycle_tests::open_request;
use crate::wire::v4::{
    CommandPlan, InitializeWorkspacePayload, InitializeWorkspaceRequest, MutationProvenance,
    RuntimeIdentity, WorkspacePlan,
};
use sha2::{Digest, Sha256};
use tracing::field::{Field, Visit};
use tracing::instrument::WithSubscriber as _;
use tracing_subscriber::{layer::Context, prelude::*, Layer};

const MARKER: &str = "F28_RUNTIME_RPC_TRANSPORT_LOSS ";

#[derive(Clone, Default)]
struct Witnesses(Arc<StdMutex<Vec<Value>>>);

impl<S: tracing::Subscriber> Layer<S> for Witnesses {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        if event.metadata().target() != "cma::runtime_rpc_transport"
            || *event.metadata().level() != tracing::Level::WARN
        {
            return;
        }
        struct Message(Option<String>);
        impl Visit for Message {
            fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    self.0 = Some(format!("{value:?}"));
                }
            }
        }
        let mut message = Message(None);
        event.record(&mut message);
        if let Some(payload) = message
            .0
            .as_deref()
            .and_then(|text| text.strip_prefix(MARKER))
        {
            self.0
                .lock()
                .unwrap()
                .push(serde_json::from_str(payload).unwrap());
        }
    }
}

fn mutations() -> [HostedMutation; 2] {
    let runtime = RuntimeIdentity {
        sandbox_id: "sandbox-fixture".into(),
        generation: 2,
        home_identity: "a".repeat(43),
        boot_id: "b".repeat(32),
    };
    let workspace = InitializeWorkspaceRequest::new_v4(
        8,
        InitializeWorkspacePayload {
            rt_op_id: "a".repeat(64),
            workspace: WorkspacePlan {
                workspace_id: "workspace-fixture".into(),
                name: "workspace".into(),
                source: crate::WorkspaceSource::Init,
                clone_depth: 1,
                repository_connection_id: None,
            },
            setup: CommandPlan {
                commands: vec![],
                timeout_seconds: 1,
                total_timeout_seconds: 1,
                output_limit_bytes: 64,
            },
        },
        MutationProvenance {
            originating_fence: 7,
            runtime: runtime.clone(),
            workspace_id: None,
        },
    );
    let mut open = open_request(&runtime, "agent-fixture");
    open.authority_fence = 9;
    [
        HostedMutation::InitializeWorkspace(workspace),
        HostedMutation::OpenComplete(open),
    ]
}

#[tokio::test]
async fn native_relay_loss_records_each_mutation_before_returning() {
    for transport_mode in [
        NativeRuntimeTransport::KubernetesPortforward,
        NativeRuntimeTransport::KubernetesExec,
    ] {
        let witnesses = Witnesses::default();
        let fixture = Fixture::start(Mode::LostResponse, transport_mode).await;
        let endpoint = fixture.endpoint().await;
        let pod_uid = &endpoint.native_binding().unwrap().1.pod_uid;
        for (index, (mutation, scope_id)) in mutations()
            .into_iter()
            .zip(["workspace-fixture", "agent-fixture"])
            .enumerate()
        {
            let url = endpoint.v4_mutation(&mutation).unwrap();
            let body = mutation.encode().unwrap();
            let response = fixture
                .transport
                .native_http(
                    &endpoint,
                    http::Method::POST,
                    url.clone(),
                    body.clone(),
                    1024,
                )
                .with_subscriber(tracing_subscriber::registry().with(witnesses.clone()))
                .await;
            assert!(matches!(response, Err(AdapterError::Unavailable(_))));
            let (fence, op, provenance) = mutation.authority();
            let provenance = provenance.unwrap();
            let events = witnesses.0.lock().unwrap();
            assert_eq!(events.len(), index + 1);
            let event = &events[index];
            assert_eq!(event["event"], "runtime_rpc_transport_loss");
            assert_eq!(event["phase"], "await_response_headers");
            assert_eq!(event["path"], url.path());
            assert_eq!(event["rt_op_id"], op);
            assert_eq!(event["fence"], fence);
            assert_eq!(event["originating_fence"], provenance.originating_fence);
            assert_eq!(event["scope_id"], scope_id);
            assert_eq!(event["sandbox_id"], provenance.runtime.sandbox_id);
            assert_eq!(event["boot_id"], provenance.runtime.boot_id);
            assert_eq!(event["runtime_generation"], provenance.runtime.generation);
            assert_eq!(event["runtime_pod_uid"], pod_uid.as_str());
            assert_eq!(
                event["wire_req_sha256"],
                format!("{:x}", Sha256::digest(body))
            );
        }
        fixture.drained().await;
        assert_eq!(fixture.state.requests.lock().unwrap().len(), 2);
    }
}

#[tokio::test]
async fn native_relay_loss_witness_excludes_http_errors_and_truncated_bodies() {
    let witnesses = Witnesses::default();
    for mutation in mutations() {
        let fixture = Fixture::start(Mode::HttpError, NativeRuntimeTransport::KubernetesExec).await;
        let endpoint = fixture.endpoint().await;
        let send = || {
            fixture
                .transport
                .native_http(
                    &endpoint,
                    http::Method::POST,
                    endpoint.v4_mutation(&mutation).unwrap(),
                    mutation.encode().unwrap(),
                    1024,
                )
                .with_subscriber(tracing_subscriber::registry().with(witnesses.clone()))
        };
        let response = send().await.unwrap();
        assert_eq!(response.status, http::StatusCode::INTERNAL_SERVER_ERROR);
        drop(response);

        // Let the existing fixture cut the connection after complete headers.
        fixture.state.fault.store(2, Ordering::SeqCst);
        assert!(matches!(send().await, Err(AdapterError::Unavailable(_))));
    }
    assert!(witnesses.0.lock().unwrap().is_empty());
}
