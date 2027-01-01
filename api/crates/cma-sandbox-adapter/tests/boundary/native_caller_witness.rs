use bytes::Bytes;
use cma_runtime_wire::wire::v4::{INITIALIZE_WORKSPACE_PATH, OPEN_AGENT_COMPLETE_PATH};
use cma_sandbox_adapter::{native_caller_witness::capture, native_caller_witness_policy::*};
use http::Method;

#[test]
fn capture_uses_exact_method_and_path() {
    let wire = Bytes::from_static(b"original");
    for path in [INITIALIZE_WORKSPACE_PATH, OPEN_AGENT_COMPLETE_PATH] {
        assert!(capture(&Method::POST, path, &wire).is_some());
        assert!(capture(&Method::GET, path, &wire).is_none());
        assert!(capture(&Method::POST, &format!("{path}/"), &wire).is_none());
    }
}

#[test]
fn both_routes_project_only_the_caller_witness_fields() {
    assert_eq!(
        witness_scope(WitnessRoute::Workspace, Some("workspace"), Some("agent")),
        Some("workspace"),
    );
    assert_eq!(
        witness_scope(WitnessRoute::Agent, Some("workspace"), Some("agent")),
        Some("agent"),
    );
    assert_eq!(
        witness_scope(WitnessRoute::Workspace, None, Some("agent")),
        None
    );
    assert_eq!(
        witness_scope(WitnessRoute::Agent, Some("workspace"), None),
        None
    );
}

#[test]
fn relay_closures_are_distinct_from_unrelated_io_errors() {
    let previous = Some(RelayFailure::UnexpectedEof);
    for blocked in [
        (true, false, false, false),
        (false, true, false, true),
        (false, false, true, true),
    ] {
        assert_eq!(
            relay_cause_step(previous, Some(blocked), RelayIoCause::Reset),
            RelayTrace::Finish(None)
        );
    }
    assert_eq!(
        relay_cause_step(previous, None, RelayIoCause::Reset),
        RelayTrace::Finish(Some(RelayFailure::ConnectionReset))
    );
    let incomplete = Some(RelayFailure::IncompleteResponse);
    assert_eq!(
        relay_cause_step(incomplete, None, RelayIoCause::Eof),
        RelayTrace::Scan(previous)
    );
    for cause in [RelayIoCause::BrokenPipe, RelayIoCause::Aborted] {
        assert_eq!(
            relay_cause_step(previous, None, cause),
            RelayTrace::Scan(previous)
        );
        assert_eq!(
            relay_cause_step(None, None, cause),
            RelayTrace::Scan(incomplete)
        );
    }
    assert_eq!(
        relay_cause_step(None, Some((false, false, false, true)), RelayIoCause::Other),
        RelayTrace::Scan(incomplete)
    );
    assert_eq!(
        relay_cause_step(previous, None, RelayIoCause::Other),
        RelayTrace::Scan(previous)
    );
    assert_eq!(
        relay_cause_step(None, None, RelayIoCause::Other),
        RelayTrace::Scan(None)
    );
}
