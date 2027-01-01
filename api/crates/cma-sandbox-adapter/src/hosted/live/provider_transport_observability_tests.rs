use std::io;
use std::sync::{Arc, Mutex};

use tracing::instrument::WithSubscriber as _;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::EnvFilter;

use super::super::*;
use super::{json_response, listener, read_request, spawn_http};
use crate::hosted::live::{HostedControlTransport as _, HostedMutation};
use crate::wire::v4::{
    MutationProvenance, RemoveWorkspacePayload, RemoveWorkspaceRequest, RuntimeIdentity,
};

#[derive(Clone, Default)]
struct LogCapture {
    bytes: Arc<Mutex<Vec<u8>>>,
}

struct CaptureWriter(Arc<Mutex<Vec<u8>>>);

impl io::Write for CaptureWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for LogCapture {
    type Writer = CaptureWriter;

    fn make_writer(&'a self) -> Self::Writer {
        CaptureWriter(self.bytes.clone())
    }
}

impl LogCapture {
    fn text(&self) -> String {
        String::from_utf8(self.bytes.lock().unwrap().clone()).expect("UTF-8 log bytes")
    }
}

fn subscriber(filter: &str, capture: LogCapture) -> impl tracing::Subscriber {
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_env_filter(EnvFilter::new(filter))
        .with_writer(capture)
        .finish()
}

fn drop_after_request(listener: tokio::net::TcpListener) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let _ = read_request(&mut stream).await;
                drop(stream);
            });
        }
    })
}

fn provenance(sandbox_id: &str) -> MutationProvenance {
    MutationProvenance {
        originating_fence: 9,
        runtime: RuntimeIdentity {
            sandbox_id: sandbox_id.into(),
            generation: 4,
            home_identity: "home-fixture".into(),
            boot_id: "c".repeat(32),
        },
        workspace_id: None,
    }
}

fn remove_mutation(sandbox_id: &str, workspace_id: &str, rt_op_id: &str) -> HostedMutation {
    HostedMutation::RemoveWorkspace(RemoveWorkspaceRequest::new_v4(
        11,
        RemoveWorkspacePayload {
            rt_op_id: rt_op_id.into(),
            workspace_id: workspace_id.into(),
            name: "secret-workspace-name-must-not-log".into(),
            agent_slots: vec![],
        },
        provenance(sandbox_id),
    ))
}

#[tokio::test]
async fn f07_remove_workspace_failed_dispatch_emits_single_audit_line_without_secrets() {
    let rt_op_id = "b".repeat(64);
    let mutation = remove_mutation("sandbox-fixture", "wks_fixture_f07", &rt_op_id);

    // 1. Native HTTP path: peer drops connection before response headers.
    let drop_listener = listener().await;
    let drop_addr = drop_listener.local_addr().unwrap();
    let drop_server = drop_after_request(drop_listener);
    let (_fixture, transport, _endpoint) =
        native_transport::tests::Fixture::forward_to(drop_addr).await;
    let handle = RuntimeHandle::new("agent-sandbox:claimed:sandbox-uid");

    let capture = LogCapture::default();
    let sub = subscriber("info", capture.clone());
    let outcome = async {
        let span = tracing::info_span!(
            "ambient_request",
            authorization = "Bearer sentinel-secret-token",
            owner = "sentinel-owner-secret",
        );
        let _entered = span.enter();
        transport.mutate(&handle, &mutation).await
    }
    .with_subscriber(sub)
    .await;
    drop_server.abort();

    assert!(matches!(outcome, Err(AdapterError::Unavailable(_))));
    let rendered = capture.text();
    let attempts: Vec<&str> = rendered
        .lines()
        .filter(|line| line.contains("runtime_request_attempt"))
        .collect();
    assert_eq!(attempts.len(), 1, "rendered:\n{rendered}");
    let line = attempts[0];
    assert!(line.contains("cma::runtime_request_audit"), "{line}");
    assert!(
        line.contains("runtime_request_attempt POST /runtime/workspaces/remove"),
        "{line}"
    );
    assert!(line.contains("workspace_id=wks_fixture_f07"), "{line}");
    assert!(line.contains("sandbox_id=sandbox-fixture"), "{line}");
    assert!(line.contains(&format!("rt_op_id={rt_op_id}")), "{line}");
    for forbidden in [
        "ambient_request",
        "sentinel-secret-token",
        "sentinel-owner-secret",
        "authorization",
        "Bearer",
        "secret-workspace-name-must-not-log",
        "http://",
        "fixture-api-credential",
    ] {
        assert!(!line.contains(forbidden), "leaked {forbidden} in {line}");
    }

    // 2. Direct HTTP path: closed runtime port fails connection after emitting 1 attempt.
    let unused = listener().await;
    let closed_addr = unused.local_addr().unwrap();
    drop(unused);
    let provider = listener().await;
    let provider_addr = provider.local_addr().unwrap();
    let endpoint_json = serde_json::json!({
        "endpoint": format!("{closed_addr}/proxy/3001"),
    });
    let _provider_task = spawn_http(provider, json_response(&endpoint_json));
    let direct = ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
        format!("http://{provider_addr}"),
        "provider-sentinel-secret",
    ))
    .unwrap();
    let direct_handle = RuntimeHandle::new("runtime-direct");
    direct
        .bind_runtime(&direct_handle, "sandbox-fixture")
        .await
        .unwrap();

    let direct_capture = LogCapture::default();
    let direct_sub = subscriber("info", direct_capture.clone());
    let direct_outcome = async {
        let span = tracing::info_span!(
            "ambient_direct",
            authorization = "Bearer direct-sentinel-secret"
        );
        let _entered = span.enter();
        direct.mutate(&direct_handle, &mutation).await
    }
    .with_subscriber(direct_sub)
    .await;
    assert!(matches!(direct_outcome, Err(AdapterError::Unavailable(_))));
    let direct_text = direct_capture.text();
    let direct_attempts: Vec<&str> = direct_text
        .lines()
        .filter(|line| line.contains("runtime_request_attempt"))
        .collect();
    assert_eq!(direct_attempts.len(), 1, "rendered:\n{direct_text}");
    assert!(direct_attempts[0].contains("workspace_id=wks_fixture_f07"));
    assert!(!direct_attempts[0].contains("direct-sentinel-secret"));
    assert!(!direct_attempts[0].contains("provider-sentinel-secret"));
    assert!(!direct_attempts[0].contains("secret-workspace-name-must-not-log"));
}

#[test]
fn audit_records_only_the_actual_workspace_removal() {
    use crate::wire::v4::{PurgeAgentSlotPayload, PurgeAgentSlotRequest};
    let provenance = provenance("actual-sandbox");
    let removal = remove_mutation("unused-request-provenance", "actual-workspace", "actual-removal");
    let purge = HostedMutation::PurgeSlot(PurgeAgentSlotRequest::new_v4(
        11,
        PurgeAgentSlotPayload {
            rt_op_id: "private-purge-operation".into(),
            slot: crate::AgentSlot::new("private-slot"),
            worktree: None,
        },
        provenance.clone(),
    ));
    let capture = LogCapture::default();
    let log = subscriber("info", capture.clone());
    tracing::subscriber::with_default(log, || {
        crate::runtime_request_audit::record_mutation_attempt(&purge, &provenance);
        crate::runtime_request_audit::record_mutation_attempt(&removal, &provenance);
    });
    let output = capture.text();
    let events: Vec<_> = output.lines().filter(|line| line.contains("runtime_request_attempt")).collect();
    assert_eq!(events.len(), 1);
    assert!(events[0].contains("workspace_id=actual-workspace"));
    assert!(events[0].contains("sandbox_id=actual-sandbox"));
    assert!(events[0].contains("rt_op_id=actual-removal"));
    assert!(!output.contains("private-purge-operation"));
    assert!(!output.contains("private-slot"));
    assert!(!output.contains("unused-request-provenance"));
}
