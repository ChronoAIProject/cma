use bytes::Bytes;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::ErrorKind;
use time::OffsetDateTime;

use super::native_caller_witness_policy::{
    relay_cause_step, witness_route, witness_scope, RelayFailure, RelayIoCause, RelayTrace,
    WitnessRoute,
};
use cma_runtime_wire::wire::v4::{INITIALIZE_WORKSPACE_PATH, OPEN_AGENT_COMPLETE_PATH};

// formal: blocked — Keep the original method, path and shared request bytes. | HTTP Method and Bytes | Use witness_route on the observed method and path, then retain the matching Runtime Wire constant. | native_caller_witness::capture_uses_exact_method_and_path
pub fn capture(method: &http::Method, path: &str, body: &Bytes) -> Option<Capture> {
    let path = match witness_route(method == &http::Method::POST, path)? {
        WitnessRoute::Workspace => INITIALIZE_WORKSPACE_PATH,
        WitnessRoute::Agent => OPEN_AGENT_COMPLETE_PATH,
    };
    // Share the exact wire bytes with Hyper so the witness can hash them on failure.
    Some(Capture {
        body: body.clone(),
        path,
    })
}

pub struct Capture {
    body: Bytes,
    path: &'static str,
}

impl Capture {
    // formal: blocked — Publish the original relay loss before returning to retry handling. | UTC clock and tracing subscriber | Preserve the exact failure label, original request bytes and observed Pod UID. | native_caller_witness::native_relay_loss_records_each_mutation_before_returning
    pub fn observe(self, pod_uid: &str, error: &hyper::Error) {
        let lost_at = OffsetDateTime::now_utc();
        let Some(failure) = classify(error) else {
            return;
        };
        let Some(event) = witness(self.path, &self.body, pod_uid, lost_at, failure) else {
            tracing::warn!(target: "cma::runtime_rpc_transport", parent: None,
                path = self.path, failure, "Runtime relay closed before headers without request identity");
            return;
        };
        // Publish in the caller's task before returning the error to retry handling.
        tracing::warn!(target: "cma::runtime_rpc_transport", parent: None,
            "F28_RUNTIME_RPC_TRANSPORT_LOSS {event}");
    }
}

// formal: blocked — Read the concrete error chain until the first terminal step. | Error source and Hyper downcast | Apply the same step to each observed cause; read source only on Scan and keep the returned failure at the end. | native_caller_witness::relay_closures_are_distinct_from_unrelated_io_errors
fn classify(error: &(dyn std::error::Error + 'static)) -> Option<&'static str> {
    let mut cause = Some(error);
    let mut failure = None;
    while let Some(current) = cause {
        let hyper = current.downcast_ref::<hyper::Error>().map(|error| {
            (
                error.is_timeout(),
                error.is_parse(),
                error.is_user(),
                error.is_incomplete_message(),
            )
        });
        // Kubernetes stream termination can surface as BrokenPipe even on a read.
        let io = match current.downcast_ref::<std::io::Error>().map(|io| io.kind()) {
            Some(ErrorKind::ConnectionReset) => RelayIoCause::Reset,
            Some(ErrorKind::UnexpectedEof) => RelayIoCause::Eof,
            Some(ErrorKind::BrokenPipe) => RelayIoCause::BrokenPipe,
            Some(ErrorKind::ConnectionAborted) => RelayIoCause::Aborted,
            _ => RelayIoCause::Other,
        };
        match relay_cause_step(failure, hyper, io) {
            RelayTrace::Finish(result) => return result.map(failure_label),
            RelayTrace::Scan(result) => failure = result,
        }
        cause = current.source();
    }
    failure.map(failure_label)
}

// formal: no decision — Give each unit variant its original distinct diagnostic label.
fn failure_label(failure: RelayFailure) -> &'static str {
    match failure {
        RelayFailure::ConnectionReset => "connection_reset",
        RelayFailure::UnexpectedEof => "unexpected_eof",
        RelayFailure::IncompleteResponse => "incomplete_response",
    }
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

// formal: blocked — Decode only the original request identity and publish its checked scope. | Serde JSON and SHA-256 library | Use the exact request path with both observed scopes and hash the unchanged wire bytes. | native_caller_witness::both_routes_project_only_the_caller_witness_fields
fn witness(
    path: &str,
    body: &[u8],
    pod_uid: &str,
    lost_at: OffsetDateTime,
    failure: &str,
) -> Option<serde_json::Value> {
    let wire: WireIdentity = serde_json::from_slice(body).ok()?;
    let route = witness_route(true, path)?;
    let scope_id = witness_scope(
        route,
        wire.request
            .workspace
            .as_ref()
            .map(|value| value.workspace_id.as_str()),
        wire.request
            .resources
            .as_ref()
            .map(|value| value.agent_id.as_str()),
    )?;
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

// formal: blocked — Format the original observation at UTC with six fraction digits. | time offset and format writer | Preserve the complete local observation after conversion to UTC. | native_caller_witness::caller_timestamp_keeps_six_fractional_digits_in_utc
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
    fn relay_closures_are_distinct_from_unrelated_io_errors() {
        for (kind, class) in [
            (ErrorKind::ConnectionReset, Some("connection_reset")),
            (ErrorKind::UnexpectedEof, Some("unexpected_eof")),
            (ErrorKind::BrokenPipe, Some("incomplete_response")),
            (ErrorKind::ConnectionAborted, Some("incomplete_response")),
            (ErrorKind::TimedOut, None),
            (ErrorKind::ConnectionRefused, None),
            (ErrorKind::InvalidData, None),
        ] {
            assert_eq!(classify(&std::io::Error::from(kind)), class);
        }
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
