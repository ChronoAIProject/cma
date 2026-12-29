#[path = "boundary/labels.rs"]
mod labels;

use cma_runtime_wire::runtime_failure::{
    NativeClaimGuardReason, RuntimeCapacityReason, RuntimeContractMismatch,
};

#[path = "boundary/scopes.rs"]
mod scopes;

#[test]
fn snapshot_capture_timestamp_preserves_seconds_and_rejects_invalid_spelling() {
    use cma_runtime_wire::home_snapshot_export::parse_capture_seconds;

    assert_eq!(parse_capture_seconds("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(
        parse_capture_seconds("1970-01-01T01:00:00.999+01:00"),
        Some(0)
    );
    assert_eq!(parse_capture_seconds("1969-12-31T23:59:58.999Z"), Some(-1));
    assert_eq!(parse_capture_seconds("1969-12-31T23:59:59.999Z"), Some(0));
    assert_eq!(parse_capture_seconds("2026-02-30T00:00:00Z"), None);
    assert_eq!(parse_capture_seconds("1970-01-01T00:00:00"), None);
}

#[test]
fn native_claim_readiness_keeps_all_exact_diagnostics() {
    use NativeClaimGuardReason::*;
    let cases: [(NativeClaimGuardReason, &str); 7] = [
        (
            Pending,
            "readiness deadline reached after a validated pending observation",
        ),
        (TimedOut, "readiness deadline reached"),
        (Unschedulable, "runtime pod is unschedulable"),
        (CrashLoop, "runtime container is in CrashLoopBackOff"),
        (ContainerBlocked, "runtime container cannot start"),
        (
            Restarting,
            "runtime container restarted during readiness observation",
        ),
        (
            Inactive,
            "runtime Pod or Sandbox is terminal or being removed",
        ),
    ];
    for (reason, expected) in cases {
        assert_eq!(reason.to_string(), expected);
    }
}

#[test]
fn capacity_reason_labels_are_exact() {
    use RuntimeCapacityReason::*;
    let reasons: [(RuntimeCapacityReason, &str); 4] = [
        (Exhausted, "exhausted"),
        (QueueFull, "queue_full"),
        (QueueTimedOut, "queue_timed_out"),
        (NativeHttpSessions, "native_http_sessions"),
    ];
    for (reason, label) in reasons {
        assert_eq!(reason.label(), label);
    }
}

#[test]
fn image_admission_error_keeps_exact_display() {
    let mismatch = RuntimeContractMismatch {
        image: "fixture-image".into(),
        expected: "4".into(),
        found: Some("3".into()),
    };
    assert_eq!(
        mismatch.to_string(),
        "runtime image fixture-image has contract label Some(\"3\"); expected exactly 4"
    );
    assert_eq!(
        RuntimeContractMismatch {
            found: None,
            ..mismatch
        }
        .to_string(),
        "runtime image fixture-image has contract label None; expected exactly 4"
    );
}

#[path = "boundary/browser_input.rs"]
mod browser_input;

#[path = "boundary/desktop_header.rs"]
mod desktop_header;

#[path = "boundary/ledger_hex.rs"]
mod ledger_hex;

#[path = "boundary/file_values.rs"]
mod file_values;

#[path = "boundary/provider_finality.rs"]
mod provider_finality;

#[path = "boundary/prompt_identity.rs"]
mod prompt_identity;

#[path = "boundary/skill_install_selection.rs"]
mod skill_install_selection;

#[path = "boundary/v4.rs"]
mod v4;

#[path = "boundary/receiver_lease.rs"]
mod receiver_lease;

#[path = "boundary/bounded_text.rs"]
mod bounded_text;

#[path = "boundary/receiver_authority.rs"]
mod receiver_authority;

#[path = "boundary/browser_command.rs"]
mod browser_command;

#[path = "boundary/wire_workspace.rs"]
mod wire_workspace;

#[path = "boundary/byte_sink.rs"]
mod byte_sink;

#[path = "boundary/agent_input.rs"]
mod agent_input;

#[path = "boundary/serde_diagnostics.rs"]
mod serde_diagnostics;

#[path = "boundary/relay.rs"]
mod relay;

#[path = "boundary/recovery.rs"]
mod recovery;
