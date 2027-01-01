//! Decisions about one retry of an Agent Stop or Delete: who may record it, when it runs again and what the log keeps.
use crate::{
    agent_log_segments::writer_plan::capacity::{segment_fits, AppendCapacity},
    agent_log_storage::{
        publication_admission::rules::Fingerprint, rollout_slots::rules::slot_fingerprint_matches,
    },
};
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    status::AgentStatus,
    OpExecPhase,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The owner of an Agent whose execution records the retry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetryOwner<'a> {
    pub agent: &'a str,
    pub member: &'a str,
    pub epoch: u64,
}

/// A failed control as its log entry names it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct FailedControl<'a> {
    pub agent: &'a str,
    pub sequence: u64,
    pub kind: MajorOpKind,
    pub operation: &'a str,
    pub origin: u64,
    pub class: &'a str,
}

/// A failure class with the text of its entry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct FailureText<'a> {
    pub class: &'a str,
    pub detail: &'a str,
}

/// The answer of the complete capacity audit of a legacy log.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyAudit<E> {
    Fits,
    Full,
    Failed(E),
}

/// What happens to the new entries of a retry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerStep {
    Keep,
    Drop,
    Replace,
}

/// The stored proof of a legacy log, before it is audited.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LegacyProof {
    pub sequence: u64,
    pub revision: u64,
    pub bytes: usize,
}

/// The operation and the position that a stored retry receipt names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredRetry<'a> {
    pub operation: Option<&'a str>,
    pub origin: Option<i64>,
    pub sequence: Option<i64>,
}

// Rule — A retry belongs to the Stop of a stopping Agent or to the Delete of a deleting one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_control_rule(status, kind, result)))]
pub fn retry_control(status: AgentStatus, kind: MajorOpKind) -> bool {
    matches!(
        (status, kind),
        (AgentStatus::Stopping, MajorOpKind::StopAgent)
            | (AgentStatus::Deleting, MajorOpKind::DeleteAgent)
    )
}

// Rule — A retry needs a named operation in execution, whose first fence is set and not above its present fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_lease_rule(*lease, result)))]
pub fn retry_lease(lease: &LeaseObservation<'_>) -> bool {
    matches!(lease.phase, OpExecPhase::Executing)
        && lease.id != ""
        && lease.origin != 0
        && lease.origin <= lease.fence
}

// Rule — Only the present owner of this Agent records a retry, as the member that holds the operation and with a real epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_holder_rule(owner, agent, member, result)))]
pub fn retry_owner(owner: Option<RetryOwner<'_>>, agent: &str, member: &str) -> bool {
    match owner {
        Some(owner) => owner.agent == agent && owner.member == member && owner.epoch > 0,
        None => false,
    }
}

// Rule — A failure class has 1 to 96 bytes, each a lowercase letter, a digit or an underscore.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_class_rule(class@, result)))]
pub fn retry_class(class: &[u8]) -> bool {
    if class.len() == 0 || class.len() > 96 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= class.len(), 1 <= class.len() <= 96,
            forall |i: int| 0 <= i < index ==> class_byte(#[trigger] class@[i]),
        decreases class.len() - index
    ))]
    while index < class.len() {
        let byte = class[index];
        if !matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_') {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A retry is recorded only for the running Stop or Delete of this Agent, by the present owner that holds the operation, and with a plain failure class.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_allowed_rule(status, lease, owner, agent, class@, result)))]
pub fn retry_allowed(
    status: AgentStatus,
    lease: &LeaseObservation<'_>,
    owner: Option<RetryOwner<'_>>,
    agent: &str,
    class: &[u8],
) -> bool {
    retry_control(status, lease.kind)
        && retry_lease(lease)
        && retry_owner(owner, agent, lease.owner)
        && retry_class(class)
}

// Rule — A stored Agent belongs to this retry when it holds the same Stop or Delete under the same first fence, at the same or an earlier fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_same_control_rule(prior, *current, result)))]
pub fn same_control(prior: Option<LeaseObservation<'_>>, current: &LeaseObservation<'_>) -> bool {
    match prior {
        Some(prior) => {
            prior.id == current.id
                && matches!(
                    (prior.kind, current.kind),
                    (MajorOpKind::StopAgent, MajorOpKind::StopAgent)
                        | (MajorOpKind::DeleteAgent, MajorOpKind::DeleteAgent)
                )
                && prior.origin == current.origin
                && prior.fence <= current.fence
        }
        None => false,
    }
}

// Rule — A retry waits at least one second and doubles its wait four times at most. The wait ends at five minutes, or at the asked wait when that is longer.
#[cfg_attr(verus_keep_ghost, verus_spec(wait =>
    requires base_ns <= 18_446_744_073_709_551_615_999_999_999,
    ensures retry_wait_rule(base_ns, attempts, wait),
))]
pub fn retry_wait(base_ns: u128, attempts: u32) -> u128 {
    let base = if base_ns < 1_000_000_000 {
        1_000_000_000
    } else {
        base_ns
    };
    let factor: u128 = match attempts {
        0 => 1,
        1 => 2,
        2 => 4,
        3 => 8,
        _ => 16,
    };
    let longest = if base > 300_000_000_000 {
        base
    } else {
        300_000_000_000
    };
    let wait = base * factor;
    if wait < longest {
        wait
    } else {
        longest
    }
}

// Rule — The wait starts at the server time, or at the last change of the Agent when that is later.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_start_rule(now_ms, updated_seconds, result)))]
pub fn starts_now(now_ms: u64, updated_seconds: u64) -> bool {
    now_ms as u128 >= updated_seconds as u128 * 1000
}

// Rule — The same failure at the end of the log is not written again.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_repeated_rule(tail, *failed, result)))]
pub fn failure_repeated(tail: Option<FailedControl<'_>>, failed: &FailedControl<'_>) -> bool {
    match tail {
        Some(tail) => {
            tail.agent == failed.agent
                && tail.sequence == failed.sequence
                && matches!(
                    (tail.kind, failed.kind),
                    (MajorOpKind::StopAgent, MajorOpKind::StopAgent)
                        | (MajorOpKind::DeleteAgent, MajorOpKind::DeleteAgent)
                )
                && tail.operation == failed.operation
                && tail.origin == failed.origin
                && tail.class == failed.class
        }
        None => false,
    }
}

// Rule — A ledger hold and a startup hold have their own text. Every other class gets the text of a refused operation.
#[cfg_attr(verus_keep_ghost, verus_spec(detail => ensures retry_detail_rule(class, *ledger, *startup, refused, detail)))]
pub fn failure_detail<'a>(
    class: &str,
    ledger: &FailureText<'a>,
    startup: &FailureText<'a>,
    refused: &'a str,
) -> &'a str {
    if class == ledger.class {
        ledger.detail
    } else if class == startup.class {
        startup.detail
    } else {
        refused
    }
}

// Rule — The log ends with a capacity marker when its last entry reports exhausted capacity with the class of a full log.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_marker_rule(exhausted, marker, result)))]
pub fn capacity_marker(exhausted: Option<&str>, marker: &str) -> bool {
    match exhausted {
        Some(class) => class == marker,
        None => false,
    }
}

// Rule — A segmented log gives a retry its normal space while the active segment has room. A full segment and a kept marker use the reserve of a Stop.
#[cfg_attr(verus_keep_ghost, verus_spec(capacity => ensures retry_segment_rule(marker, active, pending, capacity)))]
pub fn segment_capacity(marker: bool, active: (i64, i64), pending: (i64, i64)) -> AppendCapacity {
    if marker || !segment_fits(AppendCapacity::Normal, active, pending) {
        AppendCapacity::StopOrFailure
    } else {
        AppendCapacity::Normal
    }
}

// Rule — A legacy log with a kept marker uses the reserve without a new audit. Otherwise the audit decides, and only a full log uses the reserve.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires !marker ==> audit.requires(()),
        !marker ==> forall |one: LegacyAudit<E>, two: LegacyAudit<E>| #[trigger] audit.ensures((), one) && #[trigger] audit.ensures((), two) ==> one == two,
    ensures retry_audited_rule(marker, audit, result),
))]
pub fn audited_capacity<E, F: FnOnce() -> LegacyAudit<E>>(
    marker: bool,
    audit: F,
) -> Result<AppendCapacity, E> {
    if marker {
        return Ok(AppendCapacity::StopOrFailure);
    }
    match audit() {
        LegacyAudit::Fits => Ok(AppendCapacity::Normal),
        LegacyAudit::Full => Ok(AppendCapacity::StopOrFailure),
        LegacyAudit::Failed(error) => Err(error),
    }
}

// Rule — A retry is expected to settle a full log when a marker is kept, the log has its normal number of entries, or a proof of exactly this Agent leaves no room for the new bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_hint_rule(marker, sequence, revision, pending, proof, result)))]
pub fn capacity_expected(
    marker: bool,
    sequence: u64,
    revision: u64,
    pending: usize,
    proof: Option<LegacyProof>,
) -> bool {
    let (entries, bytes) = AppendCapacity::Normal.limits();
    if marker || sequence >= entries {
        return true;
    }
    match proof {
        Some(proof) => {
            proof.sequence == sequence
                && proof.revision == revision
                && (proof.bytes > bytes || pending > bytes - proof.bytes)
        }
        None => false,
    }
}

// Rule — On the reserve a kept marker takes no new entry, and a new failure becomes the one marker. Normal space keeps the entries.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retry_marker_step_rule(capacity, marker, entries, step)))]
pub fn marker_step(capacity: AppendCapacity, marker: bool, entries: usize) -> MarkerStep {
    match capacity {
        AppendCapacity::StopOrFailure => {
            if marker {
                MarkerStep::Drop
            } else if entries > 0 {
                MarkerStep::Replace
            } else {
                MarkerStep::Keep
            }
        }
        AppendCapacity::Normal | AppendCapacity::Delete => MarkerStep::Keep,
    }
}

// Rule — A kept history is asked only for a repeated failure or a kept marker, where bounded retries and logs are on and the Agent was audited recently.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_history_rule(entries, marker, retries, logs, recent, result)))]
pub fn history_kept(entries: usize, marker: bool, retries: bool, logs: bool, recent: bool) -> bool {
    (entries == 0 || marker) && retries && logs && recent
}

// Rule — A kept history is used only when it may be asked for and the stored retry still matches. The stored retry is read only after the first answer, and its error is passed on.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires retry_history_asked(entries, marker, retries, logs, recent) ==> crate::rules::answers_one_result(stored),
    ensures retry_history_use_rule(entries, marker, retries, logs, recent, stored, result),
))]
pub fn history_usable<E, F: FnOnce() -> Result<bool, E>>(
    entries: usize,
    marker: bool,
    retries: bool,
    logs: bool,
    recent: bool,
    stored: F,
) -> Result<bool, E> {
    if history_kept(entries, marker, retries, logs, recent) {
        stored()
    } else {
        Ok(false)
    }
}

// Rule — A stored retry belongs to this operation when it names the operation, its first fence and the end of the log.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_stored_rule(*stored, operation, origin, sequence, result)))]
pub fn stored_retry(stored: &StoredRetry<'_>, operation: &str, origin: u64, sequence: i64) -> bool {
    let named = match stored.operation {
        Some(named) => named == operation,
        None => false,
    };
    let begun = match stored.origin {
        Some(begun) => begun >= 0 && begun as u64 == origin,
        // A first fence above the signed range is as unreadable as a missing one.
        None => origin > i64::MAX as u64,
    };
    let ended = match stored.sequence {
        Some(ended) => ended == sequence,
        None => false,
    };
    named && begun && ended
}

// Rule — A stored digest proves a value only when it is there and has the same subtype and bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_digest_rule(stored, expected, result)))]
pub fn digest_kept(stored: Option<Fingerprint<'_>>, expected: &Fingerprint<'_>) -> bool {
    match stored {
        Some(stored) => slot_fingerprint_matches(&stored, expected),
        None => false,
    }
}

// Rule — A kept history is proved by the digest of its last entry, by the hash of its head and by a proof that ends with this Agent's log.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_history_proved_rule(tail, last, raw, head, proved, sequence, result)))]
pub fn history_proved(
    tail: Option<Fingerprint<'_>>,
    last: &Fingerprint<'_>,
    raw: Option<Fingerprint<'_>>,
    head: &Fingerprint<'_>,
    proved: u64,
    sequence: u64,
) -> bool {
    digest_kept(tail, last) && digest_kept(raw, head) && proved == sequence
}

// Rule — A retry ends the log with its own last entry, or keeps the observed one when it writes none.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures published_end_rule(written, observed, end)))]
pub fn published_end<T>(written: Option<T>, observed: Option<T>) -> Option<T> {
    match written {
        Some(entry) => Some(entry),
        None => observed,
    }
}

// Rule — Count every pending raw byte exactly once, capped only at the largest representable sum.
#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures retry_pending_bytes_rule(lengths@, total)))]
pub fn retry_pending_bytes(lengths: &[usize]) -> usize {
    let mut index = 0;
    let mut total = 0_usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= lengths@.len(),
            retry_pending_bytes_rule(lengths@.take(index as int), total),
        decreases lengths@.len() - index,
    ))]
    while index < lengths.len() {
        let next = lengths[index];
        total = total.saturating_add(next);
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(lengths@.take(index as int + 1).take(index as int) =~= lengths@.take(index as int));
            assert(lengths@.take(index as int + 1)[index as int] == next);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(lengths@.take(index as int) =~= lengths@);
    }
    total
}
