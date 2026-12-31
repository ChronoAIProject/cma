//! The choices of one retry of an Agent Stop or Delete. The transaction that records the retry stays with its caller.
use crate::{
    agent_log_segments::{publication, writer_plan::AppendCapacity},
    agent_log_storage::{
        publication_admission::{
            fingerprint,
            rules::{DigestKind, Fingerprint},
        },
        LogIntegrity,
    },
};
use cma_kit_mongo::signed;
use layer2_core::{
    agent_ownership::OwnershipToken,
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{
            SandboxStoreError, AGENT_LOG_CAPACITY_FAILURE, AGENT_RUNTIME_LEDGER_HOLD,
            AGENT_RUNTIME_LEDGER_HOLD_DETAIL, AGENT_RUNTIME_STARTUP_HOLD,
            AGENT_RUNTIME_STARTUP_HOLD_DETAIL,
        },
        Agent, AgentLogEntry, AgentLogKind, TypedFailure,
    },
};
use mongodb::bson::{Bson, Document, RawDocumentBuf};
use std::time::Duration;

pub mod history;
pub mod record;
pub mod rules;
use rules::{
    audited_capacity, capacity_expected, capacity_marker, digest_kept, failure_detail,
    failure_repeated, history_proved, marker_step, retry_class, retry_control, retry_lease,
    retry_owner, retry_wait, same_control, segment_capacity, stored_retry, FailedControl,
    FailureText, LegacyAudit, LegacyProof, MarkerStep, RetryOwner, StoredRetry,
};

pub const RETRY_FIELD: &str = "agent_control_retry";
const REFUSED_DETAIL: &str =
    "The cleanup receiver refused the numbered operation. Cleanup remains pending.";
const CAPACITY_DETAIL: &str =
    "Agent history has reached its normal capacity. Cleanup remains pending.";

// formal: core — Admit a retry only for the running Stop or Delete of its present owner, with a plain failure class. | Layer 2 Agent, lease and owner | Borrow the stored values. Also decided by rules::retry_lease, rules::retry_owner and rules::retry_class. | agent_control_retry::rules::retry_control
pub fn retry_admitted(
    agent: &Agent,
    lease: &ActiveOpLease,
    owner: Option<&OwnershipToken>,
    failure_class: &str,
) -> bool {
    retry_control(agent.status, lease.op_kind)
        && retry_lease(&lease.observe())
        && retry_owner(
            owner.map(owner_view),
            agent.id.as_str(),
            lease.owner_member.as_str(),
        )
        && retry_class(failure_class.as_bytes())
}

// formal: blocked — Borrow the owner of an execution. | Layer 2 ownership token | The Agent, the member and the epoch are passed unchanged. | control_retry::only_the_running_stop_or_delete_records_a_retry
fn owner_view(owner: &OwnershipToken) -> RetryOwner<'_> {
    RetryOwner {
        agent: owner.agent_id.as_str(),
        member: owner.instance_id.as_str(),
        epoch: owner.epoch,
    }
}

// formal: core — Report whether the Agent still holds the operation of this retry. | Layer 2 Agent and lease | Borrow both leases. | agent_control_retry::rules::same_control
pub fn same_operation(agent: &Agent, lease: &ActiveOpLease) -> bool {
    same_control(
        agent.operation_lease().map(|prior| prior.observe()),
        &lease.observe(),
    )
}

// formal: core — Wait between one second and five minutes, or as long as the caller asks. | Standard library duration | Pass the asked wait in nanoseconds and build the answer from whole seconds and the rest. | agent_control_retry::rules::retry_wait
pub fn retry_delay(base: Duration, attempts: u32) -> Duration {
    let wait = retry_wait(base.as_nanos(), attempts);
    Duration::new((wait / 1_000_000_000) as u64, (wait % 1_000_000_000) as u32)
}

// formal: core — Report whether the log ends with the marker of a full log. | Layer 2 log entry | Borrow the failure class of an exhausted capacity. | agent_control_retry::rules::capacity_marker
pub fn is_capacity_marker(tail: Option<&AgentLogEntry>) -> bool {
    capacity_marker(
        tail.and_then(|entry| exhausted(&entry.kind)),
        AGENT_LOG_CAPACITY_FAILURE,
    )
}

// formal: blocked — Name the failure class of an exhausted capacity and of no other entry. | Layer 2 log entry type | Decided by rules::capacity_marker from this class. | control_retry::only_a_full_log_ends_with_a_marker
fn exhausted(kind: &AgentLogKind) -> Option<&str> {
    match kind {
        AgentLogKind::LifecycleCapacityExhausted { failure } => Some(failure.class.as_str()),
        _ => None,
    }
}

// formal: core — Write one entry for a new failure and none for a repeated one. | Layer 2 log entry | Borrow the last entry and the failure of this retry; the next position is refused above the unsigned range. Also decided by rules::failure_detail. | agent_control_retry::rules::failure_repeated
pub fn retry_logs(
    agent: &Agent,
    next: &mut Agent,
    lease: &ActiveOpLease,
    observed_tail: Option<&AgentLogEntry>,
    failure_class: &str,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    let failed = FailedControl {
        agent: agent.id.as_str(),
        sequence: agent.conversation.last_seq,
        kind: lease.op_kind,
        operation: lease.op_id.as_str(),
        origin: lease.originating_fence(),
        class: failure_class,
    };
    if failure_repeated(observed_tail.and_then(failed_control), &failed) {
        return Ok(Vec::new());
    }
    let detail = failure_detail(
        failure_class,
        &FailureText {
            class: AGENT_RUNTIME_LEDGER_HOLD,
            detail: AGENT_RUNTIME_LEDGER_HOLD_DETAIL,
        },
        &FailureText {
            class: AGENT_RUNTIME_STARTUP_HOLD,
            detail: AGENT_RUNTIME_STARTUP_HOLD_DETAIL,
        },
        REFUSED_DETAIL,
    );
    next.conversation.last_seq = agent
        .conversation
        .last_seq
        .checked_add(1)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    Ok(vec![AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: next.conversation.last_seq,
        appended_at: next.updated_at.clone(),
        kind: AgentLogKind::ControlOperationFailed {
            op_kind: lease.op_kind,
            op_id: lease.op_id.clone(),
            originating_fence: lease.originating_fence(),
            failure: TypedFailure {
                class: failure_class.into(),
                detail: detail.into(),
            },
        },
    }])
}

// formal: blocked — Name the failed control of one entry and of no other entry. | Layer 2 log entry type | Decided by rules::failure_repeated from these values. | control_retry::the_same_failure_is_written_once
fn failed_control(entry: &AgentLogEntry) -> Option<FailedControl<'_>> {
    match &entry.kind {
        AgentLogKind::ControlOperationFailed {
            op_kind,
            op_id,
            originating_fence,
            failure,
        } => Some(FailedControl {
            agent: entry.agent_id.as_str(),
            sequence: entry.seq,
            kind: *op_kind,
            operation: op_id.as_str(),
            origin: *originating_fence,
            class: failure.class.as_str(),
        }),
        _ => None,
    }
}

// formal: blocked — Count the bytes of the new entries. | BSON raw document | The lengths of the encoded entries are added. | control_retry::a_full_log_uses_the_reserve
fn pending_bytes(pending: &[RawDocumentBuf]) -> usize {
    pending.iter().map(|raw| raw.as_bytes().len()).sum()
}

// formal: core — Choose the space of a retry in a segmented log. | BSON raw document | Pass the entries and bytes of the active segment and of the new entries. | agent_control_retry::rules::segment_capacity
pub fn segmented_retry_capacity(
    active: (i64, i64),
    pending: &[RawDocumentBuf],
    retained_marker: bool,
) -> AppendCapacity {
    segment_capacity(
        retained_marker,
        active,
        (pending.len() as i64, pending_bytes(pending) as i64),
    )
}

// formal: core — Choose the space of a retry in a legacy log. | Audit of the caller | Ask for the audit only without a kept marker. | agent_control_retry::rules::audited_capacity
pub fn legacy_retry_capacity(
    retained_marker: bool,
    audit: impl FnOnce() -> Result<(), SandboxStoreError>,
) -> Result<AppendCapacity, SandboxStoreError> {
    audited_capacity(retained_marker, || LegacyAudit::from(audit()))
}

impl From<Result<(), SandboxStoreError>> for LegacyAudit<SandboxStoreError> {
    // formal: blocked — Tell a full log from every other failure of the audit. | Layer 2 store error | Decided by rules::audited_capacity from this answer. | control_retry::only_a_full_log_is_a_full_audit
    fn from(audit: Result<(), SandboxStoreError>) -> Self {
        match audit {
            Ok(()) => Self::Fits,
            Err(SandboxStoreError::AgentLogCapacityExceeded) => Self::Full,
            Err(error) => Self::Failed(error),
        }
    }
}

// formal: core — Expect a full log before the complete audit; the answer only names the reason of the scan. | Stored log proof | Copy the end, the revision and the bytes of the proof. | agent_control_retry::rules::capacity_expected
pub fn legacy_capacity_hint(
    agent: &Agent,
    proof: Option<&LogIntegrity>,
    pending: &[RawDocumentBuf],
    retained_marker: bool,
) -> bool {
    capacity_expected(
        retained_marker,
        agent.conversation.last_seq,
        agent.revision,
        pending_bytes(pending),
        proof.map(|proof| LegacyProof {
            sequence: proof.head_seq,
            revision: proof.bound_agent_revision,
            bytes: proof.encoded_bytes,
        }),
    )
}

// A single capacity marker preserves the terminal publication reserve on
// arbitrarily many receiver retries, including changed adapter failures.
// formal: core — Keep one marker on the reserve and the new entries in the normal space. | Layer 2 log entry | Drop the new entries, or replace the first one. | agent_control_retry::rules::marker_step
pub fn select_capacity_marker(
    agent: &Agent,
    next: &mut Agent,
    capacity: AppendCapacity,
    retained_marker: bool,
    logs: &mut Vec<AgentLogEntry>,
) {
    match marker_step(capacity, retained_marker, logs.len()) {
        MarkerStep::Drop => {
            logs.clear();
            next.conversation.last_seq = agent.conversation.last_seq;
        }
        MarkerStep::Replace => {
            logs[0].kind = AgentLogKind::LifecycleCapacityExhausted {
                failure: TypedFailure {
                    class: AGENT_LOG_CAPACITY_FAILURE.into(),
                    detail: CAPACITY_DETAIL.into(),
                },
            };
        }
        MarkerStep::Keep => {}
    }
}

// The same guarded publication binds the normalized observed marker and its raw
// head hash. Any missing or changed witness requires a complete scan.
// formal: core — Report whether the stored retry still proves this end of the log. | BSON document and SHA-256 | Borrow the stored receipt first and compute the digest of the last entry only for the same operation. Also decided by rules::history_proved. | agent_control_retry::rules::stored_retry
pub fn retained_retry_matches(
    agent: &Agent,
    lease: &ActiveOpLease,
    row: &Document,
    observed: Option<&AgentLogEntry>,
    proof: Option<&LogIntegrity>,
) -> Result<bool, SandboxStoreError> {
    let (Some(tail), Ok(retry), Some(proof)) = (observed, row.get_document(RETRY_FIELD), proof)
    else {
        return Ok(false);
    };
    let sequence = signed(agent.conversation.last_seq, "retry sequence")
        .map_err(SandboxStoreError::Corrupt)?;
    if !stored_retry(
        &receipt_view(retry),
        lease.op_id.as_str(),
        lease.originating_fence(),
        sequence,
    ) {
        return Ok(false);
    }
    let digest = publication::result_digest(tail)?;
    Ok(history_proved(
        stored_digest(retry, "published_tail_digest"),
        &fingerprint(&digest),
        stored_digest(retry, "published_raw_tail_hash"),
        &head_hash(proof),
        proof.head_seq,
        agent.conversation.last_seq,
    ))
}

// formal: core — Report whether a stored retry was published on the present head of a legacy log. | BSON document | A missing receipt is corruption; borrow its hash. | agent_control_retry::rules::digest_kept
pub fn published_head_matches(
    row: &Document,
    proof: &LogIntegrity,
) -> Result<bool, SandboxStoreError> {
    let retry = row
        .get_document(RETRY_FIELD)
        .map_err(|_| SandboxStoreError::Corrupt("Agent retry receipt missing".into()))?;
    Ok(digest_kept(
        stored_digest(retry, "published_raw_tail_hash"),
        &head_hash(proof),
    ))
}

// formal: blocked — Borrow the operation and the position of a stored retry. | BSON document | A missing value and a value of another type are absent. | control_retry::each_stored_type_is_read_by_its_retry_field
fn receipt_view(retry: &Document) -> StoredRetry<'_> {
    StoredRetry {
        operation: retry.get_str("operation_id").ok(),
        origin: retry.get_i64("originating_fence").ok(),
        sequence: retry.get_i64("published_tail_seq").ok(),
    }
}

// formal: blocked — Borrow one stored digest with its subtype. | BSON document | A missing value and a value of another type are absent. | control_retry::each_stored_type_is_read_by_its_retry_field
fn stored_digest<'a>(retry: &'a Document, field: &str) -> Option<Fingerprint<'a>> {
    match retry.get(field) {
        Some(Bson::Binary(digest)) => Some(fingerprint(digest)),
        _ => None,
    }
}

// formal: no decision — Borrow the hash of the last entry as a generic binary value.
fn head_hash(proof: &LogIntegrity) -> Fingerprint<'_> {
    Fingerprint {
        kind: DigestKind::Generic,
        bytes: &proof.head_hash,
    }
}
