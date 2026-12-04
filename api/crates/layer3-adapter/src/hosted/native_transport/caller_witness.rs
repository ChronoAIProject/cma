use bytes::Bytes;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::ErrorKind;
use std::sync::OnceLock;
use time::OffsetDateTime;
use tokio::sync::mpsc::{self, Permit, Sender};

use super::RuntimeEndpoint;
use crate::wire::v4::{INITIALIZE_WORKSPACE_PATH, OPEN_AGENT_COMPLETE_PATH};

const MAX_CAPTURE_BYTES: usize = 2 * 1024 * 1024;
const QUEUE_CAPACITY: usize = 4;

static WRITER: OnceLock<Option<Sender<Loss>>> = OnceLock::new();

pub(in crate::hosted::provider_transport) fn initialize() {
    WRITER.get_or_init(|| {
        let (sender, mut receiver) = mpsc::channel::<Loss>(QUEUE_CAPACITY);
        std::thread::Builder::new()
            .name("runtime-caller-witness".into())
            .spawn(move || {
                while let Some(loss) = receiver.blocking_recv() {
                    loss.write();
                }
            })
            .ok()?;
        Some(sender)
    });
}

pub(super) fn capture(
    method: &http::Method,
    path: &str,
    capacity: usize,
    body: &Bytes,
) -> Option<Capture<'static>> {
    if !tracing::enabled!(target: "cma::runtime_rpc_transport", tracing::Level::WARN) {
        return None;
    }
    Capture::reserve(WRITER.get()?.as_ref()?, method, path, capacity, body)
}

pub(super) struct Capture<'queue> {
    body: Bytes,
    permit: Permit<'queue, Loss>,
    path: &'static str,
}

impl<'queue> Capture<'queue> {
    fn reserve(
        sender: &'queue Sender<Loss>,
        method: &http::Method,
        path: &str,
        capacity: usize,
        body: &Bytes,
    ) -> Option<Self> {
        if method != http::Method::POST || capacity > MAX_CAPTURE_BYTES {
            return None;
        }
        let path = match path {
            INITIALIZE_WORKSPACE_PATH => INITIALIZE_WORKSPACE_PATH,
            OPEN_AGENT_COMPLETE_PATH => OPEN_AGENT_COMPLETE_PATH,
            _ => return None,
        };
        // A permit covers both an in-flight capture and its eventual queued record.
        let permit = sender.try_reserve().ok()?;
        Some(Self {
            body: body.clone(),
            permit,
            path,
        })
    }

    pub(super) fn enqueue(
        self,
        endpoint: &RuntimeEndpoint,
        error: hyper::Error,
        lost_at: OffsetDateTime,
    ) {
        let Some((_, binding)) = endpoint.native_binding() else {
            return;
        };
        let pod_uid = &binding.pod_uid;
        if pod_uid.is_empty() || pod_uid.len() > 128 {
            return;
        }
        self.permit.send(Loss {
            body: self.body,
            path: self.path,
            pod_uid: pod_uid.clone(),
            error,
            lost_at,
            dispatch: tracing::dispatcher::get_default(Clone::clone),
        });
    }
}

struct Loss {
    body: Bytes,
    path: &'static str,
    pod_uid: String,
    error: hyper::Error,
    lost_at: OffsetDateTime,
    dispatch: tracing::Dispatch,
}

impl Loss {
    fn write(self) {
        let Some(failure) = classify(&self.error) else {
            return;
        };
        let Some(event) = witness(self.path, &self.body, &self.pod_uid, self.lost_at, failure)
        else {
            return;
        };
        tracing::dispatcher::with_default(&self.dispatch, || {
            tracing::warn!(target: "cma::runtime_rpc_transport", parent: None,
                "F28_RUNTIME_RPC_TRANSPORT_LOSS {event}");
        });
    }
}

fn classify(error: &hyper::Error) -> Option<&'static str> {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(error);
    let mut failure = error
        .is_incomplete_message()
        .then_some("incomplete_response");
    while let Some(current) = cause {
        match current.downcast_ref::<std::io::Error>().map(|io| io.kind()) {
            Some(ErrorKind::ConnectionReset) => return Some("connection_reset"),
            Some(ErrorKind::UnexpectedEof) => failure = Some("unexpected_eof"),
            _ => {}
        }
        cause = current.source();
    }
    failure
}

#[derive(Deserialize)]
struct WireIdentity {
    request: RequestIdentity,
    provenance: ProvenanceIdentity,
    authority_fence: u64,
}

#[derive(Deserialize)]
struct RequestIdentity {
    rt_op_id: String,
    workspace: Option<WorkspaceIdentity>,
    resources: Option<AgentIdentity>,
}

#[derive(Deserialize)]
struct WorkspaceIdentity {
    workspace_id: String,
}

#[derive(Deserialize)]
struct AgentIdentity {
    agent_id: String,
}

#[derive(Deserialize)]
struct ProvenanceIdentity {
    originating_fence: u64,
    runtime: RuntimeIdentity,
}

#[derive(Deserialize)]
struct RuntimeIdentity {
    sandbox_id: String,
    boot_id: String,
    generation: u64,
}

fn witness(
    path: &str,
    body: &[u8],
    pod_uid: &str,
    lost_at: OffsetDateTime,
    failure: &str,
) -> Option<serde_json::Value> {
    let wire: WireIdentity = serde_json::from_slice(body).ok()?;
    let scope_id = match path {
        INITIALIZE_WORKSPACE_PATH => wire.request.workspace?.workspace_id,
        OPEN_AGENT_COMPLETE_PATH => wire.request.resources?.agent_id,
        _ => return None,
    };
    let runtime = wire.provenance.runtime;
    Some(serde_json::json!({
        "event": "runtime_rpc_transport_loss",
        "phase": "await_response_headers",
        "utc": format_caller_utc(lost_at),
        "failure": failure,
        "method": "POST",
        "path": path,
        "sandbox_id": runtime.sandbox_id,
        "rt_op_id": wire.request.rt_op_id,
        "scope_id": scope_id,
        "fence": wire.authority_fence,
        "originating_fence": wire.provenance.originating_fence,
        "boot_id": runtime.boot_id,
        "runtime_generation": runtime.generation,
        "runtime_pod_uid": pod_uid,
        "wire_req_sha256": format!("{:x}", Sha256::digest(body)),
    }))
}

fn format_caller_utc(observed: OffsetDateTime) -> String {
    let utc = observed.to_offset(time::UtcOffset::UTC);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:06}Z",
        utc.year(),
        utc.month() as u8,
        utc.day(),
        utc.hour(),
        utc.minute(),
        utc.second(),
        utc.microsecond(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use time::{Duration, UtcOffset};

    #[test]
    fn reserve_rejects_oversized_allocations_and_saturated_queues() {
        let (sender, mut receiver) = mpsc::channel(1);
        let oversized = Vec::<u8>::with_capacity(MAX_CAPTURE_BYTES + 1);
        let capacity = oversized.capacity();
        let oversized = Bytes::from(oversized);
        let reserve = |capacity, body| {
            Capture::reserve(
                &sender,
                &http::Method::POST,
                INITIALIZE_WORKSPACE_PATH,
                capacity,
                body,
            )
        };
        assert!(reserve(capacity, &oversized).is_none());
        let body = Bytes::from_static(b"{}");
        let admitted = reserve(body.len(), &body).unwrap();
        assert!(reserve(body.len(), &body).is_none());
        assert!(matches!(
            receiver.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ));
        drop(admitted);
        assert!(reserve(body.len(), &body).is_some());
        receiver.close();
        assert!(reserve(body.len(), &body).is_none());
    }

    #[test]
    fn caller_timestamp_keeps_six_fractional_digits_in_utc() {
        let epoch = OffsetDateTime::UNIX_EPOCH;
        let observed = (epoch + Duration::nanoseconds(151_430_123))
            .to_offset(UtcOffset::from_hms(1, 0, 0).unwrap());

        assert_eq!(format_caller_utc(epoch), "1970-01-01T00:00:00.000000Z");
        assert_eq!(format_caller_utc(observed), "1970-01-01T00:00:00.151430Z");
    }

    #[test]
    fn both_routes_project_only_the_caller_witness_fields() {
        let lost_at = OffsetDateTime::UNIX_EPOCH + Duration::microseconds(151_430);
        for (path, target, identity) in [
            (INITIALIZE_WORKSPACE_PATH, "workspace", "workspace_id"),
            (OPEN_AGENT_COMPLETE_PATH, "resources", "agent_id"),
        ] {
            let raw = json!({
                "authority_fence": 8,
                "request": {
                    "rt_op_id": "synthetic-op",
                    (target): { (identity): "synthetic-scope", "extra": ["fixture-only"] },
                },
                "provenance": {
                    "originating_fence": 7,
                    "runtime": { "sandbox_id": "synthetic-sandbox", "boot_id": "synthetic-boot", "generation": 2 },
                },
            });
            let body = serde_json::to_vec(&raw).unwrap();
            assert_eq!(
                witness(path, &body, "synthetic-pod", lost_at, "connection_reset").unwrap(),
                json!({
                    "event": "runtime_rpc_transport_loss",
                    "phase": "await_response_headers",
                    "utc": "1970-01-01T00:00:00.151430Z",
                    "failure": "connection_reset",
                    "method": "POST",
                    "path": path,
                    "sandbox_id": "synthetic-sandbox",
                    "rt_op_id": "synthetic-op",
                    "scope_id": "synthetic-scope",
                    "fence": 8,
                    "originating_fence": 7,
                    "boot_id": "synthetic-boot",
                    "runtime_generation": 2,
                    "runtime_pod_uid": "synthetic-pod",
                    "wire_req_sha256": format!("{:x}", Sha256::digest(&body)),
                })
            );
            let mut incomplete = raw;
            incomplete["request"][target] = serde_json::Value::Null;
            let incomplete = serde_json::to_vec(&incomplete).unwrap();
            assert!(witness(
                path,
                &incomplete,
                "synthetic-pod",
                lost_at,
                "connection_reset"
            )
            .is_none());
        }
    }
}
