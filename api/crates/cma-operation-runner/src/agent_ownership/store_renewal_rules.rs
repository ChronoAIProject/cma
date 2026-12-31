//! Decide the time window, the completeness and the answer of a stored renewal.

use super::{acquisition_rules::AttemptEnd, STORE_DEADLINE_MS};
use crate::ownership::{same_owner, LifecycleResource, OwnerIdentity};
use cma_sandbox_domain::ownership::OwnershipError;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("store_renewal_rules_spec.rs");

/// The time from the first sample to the write's deadline and to the end of its queueing.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenewalWindow {
    pub total_ns: u64,
    pub admission_ns: u64,
}

/// What the commit reply proved before a readback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitProof {
    Confirmed,
    Unknown,
}

/// How a lifecycle renewal answers its caller.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleAnswer<E> {
    AllRenewed,
    ReadBack(CommitProof),
    Repeat(E),
    Unavailable(E),
}

/// How one owner renewal ended for its caller.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenewalEnd {
    Leased,
    Unadmitted,
    Stale,
    Incompatible,
    Invalid,
    Unavailable,
    Elapsed,
}

/// The statuses that end a lifecycle resource.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalStatuses {
    Delivery,
    Workload,
}

/// Rule — A failed renewal is recorded under its own cause. Only a lease counts as success, and a missing permit counts as an unavailable store.
#[cfg_attr(verus_keep_ghost, verus_spec(cause => ensures renewal_failure_result(end, cause)))]
pub fn renewal_failure(end: RenewalEnd) -> Option<&'static str> {
    match end {
        RenewalEnd::Leased => None,
        RenewalEnd::Stale => Some("stale"),
        RenewalEnd::Incompatible => Some("incompatible_protocol"),
        RenewalEnd::Invalid => Some("invalid_record"),
        RenewalEnd::Unadmitted | RenewalEnd::Unavailable => Some("store_unavailable"),
        RenewalEnd::Elapsed => Some("transaction_deadline"),
    }
}

/// Rule — An outbox entry ends by delivery. Every other lifecycle resource ends with its workload.
#[cfg_attr(verus_keep_ghost, verus_spec(statuses => ensures terminal_statuses_result(resource, statuses)))]
pub fn terminal_statuses(resource: LifecycleResource) -> TerminalStatuses {
    match resource {
        LifecycleResource::Outbox => TerminalStatuses::Delivery,
        LifecycleResource::Sandbox | LifecycleResource::Workspace | LifecycleResource::Agent => {
            TerminalStatuses::Workload
        }
    }
}

/// Rule — A renewal command is sent only if its encoded filter stays within the given limit.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures command_size_result(bytes, longest, fits)))]
pub fn command_fits(bytes: usize, longest: usize) -> bool {
    bytes <= longest
}

/// Rule — After an unknown commit, the owners are read back only behind a read of the member row at a known operation time.
#[cfg_attr(verus_keep_ghost, verus_spec(ordered => ensures ordered_readback_result(members, operation_time, ordered)))]
pub fn readback_is_ordered(members: u64, operation_time: Option<u32>) -> bool {
    match operation_time {
        Some(_) => members == 1,
        None => false,
    }
}

/// Rule — A batch holds each Agent once, and every token names the batch's one member.
#[cfg_attr(verus_keep_ghost, verus_spec(joins => ensures batch_member_result(member, token_member, repeated, joins)))]
pub fn token_joins_batch(member: &str, token_member: &str, repeated: bool) -> bool {
    !repeated && token_member == member
}

/// Rule — A renewal never outlasts the store deadline. A caller's own cutoff also keeps a quarter of the window free of queueing.
#[cfg_attr(verus_keep_ghost, verus_spec(window => ensures store_renewal_window_result(caller_ns, window)))]
pub fn renewal_window(caller_ns: Option<u128>) -> RenewalWindow {
    let longest_ns = STORE_DEADLINE_MS * 1_000_000;
    match caller_ns {
        None => RenewalWindow {
            total_ns: longest_ns,
            admission_ns: longest_ns,
        },
        Some(caller) => {
            let total_ns = if caller < longest_ns as u128 {
                caller as u64
            } else {
                longest_ns
            };
            RenewalWindow {
                total_ns,
                admission_ns: total_ns - total_ns / 4,
            }
        }
    }
}

/// Rule — A batch is complete only if the store returned as many owners as the batch names and every named owner has the same Agent, member, epoch and protocol.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures complete_batch_result(found, observed@, named@, complete)))]
pub fn batch_is_complete(
    found: u64,
    observed: &[Option<OwnerIdentity<'_>>],
    named: &[OwnerIdentity<'_>],
) -> bool {
    if found != named.len() as u64 || observed.len() != named.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= named.len(), observed.len() == named.len(),
            forall|i: int| 0 <= i < index ==> names_owner(#[trigger] observed@[i], named@[i]),
        decreases named.len() - index,
    ))]
    while index < named.len() {
        match observed[index] {
            Some(owner) if same_owner(named[index], owner) => {}
            _ => return false,
        }
        index += 1;
    }
    true
}

/// Rule — A readback confirms a batch only if it returns every proposed lease with its exact owner and expiry, and nothing else.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures confirmed_batch_result(found, observed@, proposed@, confirmed)))]
pub fn readback_confirms_batch(
    found: u64,
    observed: &[Option<(OwnerIdentity<'_>, i64)>],
    proposed: &[(OwnerIdentity<'_>, i64)],
) -> bool {
    if found != proposed.len() as u64 || observed.len() != proposed.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= proposed.len(), observed.len() == proposed.len(),
            forall|i: int| 0 <= i < index ==> names_lease(#[trigger] observed@[i], proposed@[i]),
        decreases proposed.len() - index,
    ))]
    while index < proposed.len() {
        match observed[index] {
            Some((owner, expires_at_ms))
                if same_owner(proposed[index].0, owner) && expires_at_ms == proposed[index].1 => {}
            _ => return false,
        }
        index += 1;
    }
    true
}

/// Rule — A renewal that was never admitted is unavailable. A returned lease and an original error stay as they are.
#[cfg_attr(verus_keep_ghost, verus_spec(renewed => ensures admitted_renewal_result(result, cause, renewed)))]
pub fn admitted_renewal<Lease>(
    result: Result<Option<Lease>, OwnershipError>,
    cause: String,
) -> Result<Lease, OwnershipError> {
    match result {
        Ok(Some(lease)) => Ok(lease),
        Ok(None) => Err(OwnershipError::Unavailable(cause)),
        Err(error) => Err(error),
    }
}

/// Rule — A confirmed commit renews every resource only if the store matched all of them and all are still live. Any other confirmed commit and every unknown one is read back. Only a known abort repeats the write.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures lifecycle_answer_result(end, matched, live, captured, answer)))]
pub fn lifecycle_answer<E>(
    end: AttemptEnd<E>,
    matched: u64,
    live: usize,
    captured: usize,
) -> LifecycleAnswer<E> {
    match end {
        AttemptEnd::Committed if matched == captured as u64 && live == captured => {
            LifecycleAnswer::AllRenewed
        }
        AttemptEnd::Committed => LifecycleAnswer::ReadBack(CommitProof::Confirmed),
        AttemptEnd::Unknown(_) => LifecycleAnswer::ReadBack(CommitProof::Unknown),
        AttemptEnd::KnownAbort(error) => LifecycleAnswer::Repeat(error),
        AttemptEnd::Failed(error) => LifecycleAnswer::Unavailable(error),
    }
}

/// Rule — After an unknown commit, a readback that confirms no resource proves nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(unproved => ensures lifecycle_readback_result(proof, confirmed, unproved)))]
pub fn readback_proves_nothing(proof: CommitProof, confirmed: usize) -> bool {
    match proof {
        CommitProof::Unknown => confirmed == 0,
        CommitProof::Confirmed => false,
    }
}

/// Rule — Each repeat waits twice as long as the last one, up to the caller's longest wait.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures retry_delay_result(delay_ms, longest_ms, next)))]
pub fn next_retry_delay_ms(delay_ms: u64, longest_ms: u64) -> u64 {
    match delay_ms.checked_mul(2) {
        Some(doubled) if doubled < longest_ms => doubled,
        _ => longest_ms,
    }
}

/// Rule — A lease ends its full length after the server's time, or not at all if that time cannot be stored.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures lease_end_result(now_ms, lease_ms, end)))]
pub fn lease_end_ms(now_ms: i64, lease_ms: u64) -> Option<i64> {
    if lease_ms > i64::MAX as u64 {
        return None;
    }
    now_ms.checked_add(lease_ms as i64)
}
