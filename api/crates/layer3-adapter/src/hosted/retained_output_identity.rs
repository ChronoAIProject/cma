//! Classify the session ID on a scoped retained-output frame.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_output_identity_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) enum SessionIdCheck {
    Missing,
    NonString,
    String { matches_session: bool },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_id_refusal_rule(id, result)))]
pub(super) fn session_id_refusal(id: SessionIdCheck) -> Option<&'static str> {
    match id {
        SessionIdCheck::Missing => Some("missing"),
        SessionIdCheck::NonString => Some("not_string"),
        SessionIdCheck::String { matches_session } => {
            if matches_session {
                None
            } else {
                Some("different")
            }
        }
    }
}

/// The Runtime journal covers the original position and its ACK is durable at readback.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures retained_control_output_rule(initial, current, stream, acknowledged, observed, acknowledged_digest, accepted)
))]
pub fn retained_control_output_covers(
    initial: (Option<&str>, u64, Option<&str>),
    current: (Option<&str>, u64, Option<&str>),
    stream: &str,
    acknowledged: u64,
    observed: u64,
    acknowledged_digest: Option<&str>,
) -> bool {
    let (initial_stream, initial_cursor, initial_digest) = initial;
    let (current_stream, current_cursor, current_digest) = current;
    if initial_cursor > current_cursor
        || initial_cursor > observed
        || acknowledged > current_cursor
        || acknowledged > observed
    {
        return false;
    }
    if let Some(expected) = initial_stream {
        if expected != stream {
            return false;
        }
    }
    if let Some(expected) = current_stream {
        if expected != stream {
            return false;
        }
    }
    if initial_cursor == current_cursor && initial_digest != current_digest {
        return false;
    }
    match acknowledged_digest {
        Some(ack) => {
            (acknowledged != initial_cursor || Some(ack) == initial_digest)
                && (acknowledged != current_cursor || Some(ack) == current_digest)
        }
        None => true,
    }
}

/// A native approval must name the same request before an answer can rejoin it.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures retained_control_approval_rule(expected, native, matches)
))]
pub fn retained_control_approval_matches(expected: Option<&str>, native: Option<&str>) -> bool {
    match expected {
        None => true,
        Some(id) => native == Some(id),
    }
}

/// A retained Ready must have a current stream and a consistent prefix and digest.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures retained_ready_rule(nonzero_stream, same_stream, acknowledged, retained, observed, has_digest, valid_digest, valid)
))]
pub fn retained_ready_matches(
    nonzero_stream: bool,
    same_stream: bool,
    acknowledged: u64,
    retained: u64,
    observed: u64,
    has_digest: bool,
    valid_digest: bool,
) -> bool {
    nonzero_stream
        && same_stream
        && acknowledged.checked_add(1) == Some(retained)
        && acknowledged <= observed
        && if acknowledged == 0 {
            !has_digest
        } else {
            valid_digest
        }
}

/// The original adapter failure variant, without its diagnostic payload.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedFailure {
    PromptNotWritten,
    InputAuthorityUnavailable,
    Unavailable,
    DesktopStarting,
    DesktopFailed,
    NativeClaimNotReady,
    Rejected,
    InitializeWorkspaceDiscarded,
    AdmittedSandboxSpecDrift,
    NativePoolConfigurationDrift,
    NativePoolBindingUidMismatch,
    NativePoolTargetWatermarkDrift,
    NativePoolTargetSuperseded,
    NativePoolDrainUnrecordedClaim,
    NativePoolDrainAttachedMember,
    NativePoolDefinitionAbsent,
    AccessRevoked,
    StaleFence,
    SkillUpgradeRefused,
    OperationIdentityConflict,
    RuntimeLedgerHold,
    RuntimeStartupHold,
    AtCapacity,
    TransactionCleanupCapacityExhausted,
    RuntimeCapacity,
    Unsupported,
    RuntimeContractMismatch,
    RuntimeTargetStartupExited,
}

/// Rule — Only an operation identity conflict survives a failed retained-output check.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_recovery_error_rule(failure, identity_conflict, unavailable, result)
))]
pub fn retained_recovery_error<E>(
    failure: RetainedFailure,
    identity_conflict: E,
    unavailable: E,
) -> E {
    if matches!(failure, RetainedFailure::OperationIdentityConflict) {
        identity_conflict
    } else {
        unavailable
    }
}
