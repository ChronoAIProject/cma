//! Validate the current and retained guidance before admitting managed context.

use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;
use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A managed write needs the original owner on an active parent with no checkpoint capture.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_writer_parent_rule(owner, parent_owner, status, checkpoint, result)))]
pub fn refresh_writer_parent<C>(
    owner: &str,
    parent_owner: &str,
    status: SandboxStatus,
    checkpoint: Option<&C>,
) -> bool {
    owner == parent_owner && matches!(status, SandboxStatus::Active) && checkpoint.is_none()
}

// Rule — Admit the original refresh write only while that sequence is dispatch-fenced.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_writer_operation_rule(sequence, operation, result)))]
pub fn refresh_writer_operation(
    sequence: u64,
    operation: Option<(u64, AgentOperationDelivery, bool)>,
) -> bool {
    matches!(
        operation,
        Some((observed, AgentOperationDelivery::DispatchFenced, true)) if observed == sequence
    )
}

// Rule — Maintenance uses the original parent guard only when the parent permits immediate dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_parent_rule(parent, queued, result)))]
pub fn refresh_parent<P>(parent: P, queued: bool) -> Option<P> {
    if queued {
        None
    } else {
        Some(parent)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshAdmission<E> {
    Conflict,
    Refused(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshCommit<E> {
    Dispatch,
    Retry,
    Return(E),
}

// Rule — A committed refresh dispatches. Only conflict retries, and other failures return the original error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_commit_rule(admission, result)))]
pub fn refresh_commit<E>(admission: Result<(), RefreshAdmission<E>>) -> RefreshCommit<E> {
    match admission {
        Ok(()) => RefreshCommit::Dispatch,
        Err(RefreshAdmission::Conflict) => RefreshCommit::Retry,
        Err(RefreshAdmission::Refused(error)) => RefreshCommit::Return(error),
    }
}

// Rule — When present, the original pinned guidance takes precedence over the requested value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_guidance_rule(pinned, requested, result)))]
pub fn refresh_guidance<'a>(pinned: Option<&'a str>, requested: &'a str) -> &'a str {
    match pinned {
        Some(pinned) => pinned,
        None => requested,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshSource<'a> {
    Context,
    Transport(&'a str),
}

// Rule — Only a supplied service origin selects a transport receipt, and that origin is retained exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_source_rule(origin, result)))]
pub fn refresh_source(origin: Option<&str>) -> RefreshSource<'_> {
    match origin {
        Some(origin) => RefreshSource::Transport(origin),
        None => RefreshSource::Context,
    }
}

// Rule — A received readiness receipt keeps its exact value and the origin of the request that produced it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_receipt_rule(source, receipt, result)))]
pub fn refresh_receipt<R>(source: RefreshSource<'_>, receipt: Option<R>) -> Option<(R, Option<&str>)> {
    let origin = match source {
        RefreshSource::Context => None,
        RefreshSource::Transport(origin) => Some(origin),
    };
    match receipt {
        Some(receipt) => Some((receipt, origin)),
        None => None,
    }
}

// Rule — A managed refresh can start only for a revision newer than the settled revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_pending_rule(settled, requested, result)))]
pub fn refresh_pending(settled: u64, requested: u64) -> bool {
    settled < requested
}

// Rule — Observe the cooldown only for an exact refresh revision with a known pre-write failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_failure_rule(requested, previous, delivery, result)))]
pub fn refresh_failure(
    requested: u64,
    previous: Option<u64>,
    delivery: AgentOperationDelivery,
) -> bool {
    previous == Some(requested) && matches!(delivery, AgentOperationDelivery::PreWriteFailed)
}

// Rule — Check the current and retained guidance for a nonempty, NUL-free value within 16 KiB. Admission also needs a nonzero revision and at most eight prior entries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guidance_rule(revision, text, prior, result)))]
pub fn guidance(revision: Option<u64>, text: &[u8], prior: &[String]) -> bool {
    if revision == Some(0) || prior.len() > 8 {
        return false;
    }
    let mut entry = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            entry <= prior.len() + 1,
            prior.len() <= 8,
            revision != Some(0u64),
            forall|i: int| 0 <= i < entry ==> valid_guidance_bytes(#[trigger] guidance_entry(text, prior, i)),
        decreases prior.len() + 1 - entry,
    ))]
    while entry <= prior.len() {
        let bytes = if entry == 0 { text } else { prior[entry - 1].as_str().as_bytes() };
        if bytes.is_empty() || bytes.len() > 16 * 1024 {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!valid_guidance_bytes(guidance_entry(text, prior, entry as int)));
            }
            return false;
        }
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                index <= bytes.len(),
                entry <= prior.len(),
                0 < bytes.len() <= 16 * 1024,
                bytes@ == guidance_entry(text, prior, entry as int),
                forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] != 0,
            decreases bytes.len() - index,
        ))]
        while index < bytes.len() {
            if bytes[index] == 0 {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert((guidance_entry(text, prior, entry as int))[index as int] == 0);
                    assert(!valid_guidance_bytes(guidance_entry(text, prior, entry as int)));
                    assert(!(forall|i: int| 0 <= i <= prior@.len() ==> valid_guidance_bytes(#[trigger] guidance_entry(text, prior, i))));
                }
                return false;
            }
            index += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(valid_guidance_bytes(guidance_entry(text, prior, entry as int)));
        }
        entry += 1;
    }
    true
}

// Rule — A parseable failure suppresses a retry through the first 29 elapsed seconds, including times before the failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_cooldown_rule(times, result)))]
pub fn refresh_cooldown(times: Option<(u64, u64)>) -> bool {
    match times {
        Some((failed, now)) => now.saturating_sub(failed) < 30,
        None => false,
    }
}
