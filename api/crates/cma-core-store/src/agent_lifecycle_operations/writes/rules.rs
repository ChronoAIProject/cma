//! Decide how long a claimed operation waits, what counts as progress and when its claim is lost.
use cma_types::StoreError;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The whole time that a parent has to become ready.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const READY_BUDGET_MS: i64 = 600_000;

// Rule — A write under a claim counts only when exactly its operation was found; otherwise the claim is lost.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_write_rule(matched, result)))]
pub fn claimed_write(matched: u64) -> Result<(), StoreError> {
    if matched == 1 {
        Ok(())
    } else {
        Err(StoreError::RevisionConflict {
            expected: 0,
            actual: 1,
        })
    }
}

// Rule — A retry waits five seconds, twice as long after each further attempt, and never more than a minute.
#[cfg_attr(verus_keep_ghost, verus_spec(delay => ensures lifecycle_retry_rule(attempts, delay)))]
pub fn retry_delay_ms(attempts: u32) -> i64 {
    match attempts {
        0 | 1 => 5_000,
        2 => 10_000,
        3 => 20_000,
        4 => 40_000,
        _ => 60_000,
    }
}

/// The next attempt after a refusal of the quota.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QuotaRetry {
    pub delay_ms: i64,
    /// The refusals that are recorded with it.
    pub refusals: i64,
}

// Rule — The first refusal of the quota waits five seconds and the second one ten; a later one is final.
#[cfg_attr(verus_keep_ghost, verus_spec(retry => ensures lifecycle_quota_rule(refusals, retry)))]
pub fn quota_retry(refusals: Option<u32>) -> Option<QuotaRetry> {
    match refusals {
        None => Some(QuotaRetry {
            delay_ms: 5_000,
            refusals: 1,
        }),
        Some(1) => Some(QuotaRetry {
            delay_ms: 10_000,
            refusals: 2,
        }),
        Some(_) => None,
    }
}

// Rule — The time left ends at the deadline and is never more than the whole budget.
#[cfg_attr(verus_keep_ghost, verus_spec(left => ensures lifecycle_budget_rule(deadline, now, left)))]
pub fn ready_budget_ms(deadline: i64, now: i64) -> u64 {
    let left = deadline as i128 - now as i128;
    if left <= 0 {
        0
    } else if left >= READY_BUDGET_MS as i128 {
        READY_BUDGET_MS as u64
    } else {
        left as u64
    }
}

// Rule — One write records one or two adjacent observations.
#[cfg_attr(verus_keep_ghost, verus_spec(fit => ensures lifecycle_observations_rule(count, fit)))]
pub fn observations_fit(count: usize) -> bool {
    count == 1 || count == 2
}

/// The compared fields of one event.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct EventFacts<'a> {
    pub phase: &'a str,
    pub status: &'a str,
    pub sequence: u64,
}

// Rule — A transition is recorded when an event of its phase has the same status or was already ready.
#[cfg_attr(verus_keep_ghost, verus_spec(recorded => ensures lifecycle_progress_rule(known, phase, status, recorded)))]
pub fn progress_recorded(known: &[EventFacts<'_>], phase: &str, status: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= known@.len(),
            forall |i: int| 0 <= i < index ==> !records_progress(#[trigger] known@[i], phase, status),
        decreases known@.len() - index,
    ))]
    while index < known.len() {
        let event = known[index];
        if event.phase == phase && (event.status == status || event.status == "ready") {
            return true;
        }
        index += 1;
    }
    false
}

// Rule — New events are numbered after the highest stored number, or after zero.
#[cfg_attr(verus_keep_ghost, verus_spec(highest => ensures lifecycle_highest_rule(known, highest)))]
pub fn highest_sequence(known: &[EventFacts<'_>]) -> u64 {
    let mut highest = 0;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= known@.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] known@[i]).sequence <= highest,
            highest == 0 || exists |i: int| 0 <= i < index && (#[trigger] known@[i]).sequence == highest,
        decreases known@.len() - index,
    ))]
    while index < known.len() {
        if known[index].sequence > highest {
            highest = known[index].sequence;
        }
        index += 1;
    }
    highest
}

// Rule — The next number follows directly, and there is none beyond the signed numbers that the store keeps.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures lifecycle_sequence_rule(sequence, next)))]
pub fn next_sequence(sequence: u64) -> Option<u64> {
    if sequence < i64::MAX as u64 {
        Some(sequence + 1)
    } else {
        None
    }
}

/// The worker outcome that gives up this lifecycle claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimEnd<'a, T> {
    Retry(i64),
    Connection(T),
    Success(&'a str, T),
}

/// The state and payload of the released operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimRelease<'a, T> {
    pub status: &'static str,
    pub phase: Option<&'static str>,
    pub retry_ms: Option<i64>,
    pub connection: Option<T>,
    pub agent: Option<&'a str>,
    pub receipt: Option<T>,
}

// Rule — A retry is queued, a missing connection waits thirty server seconds, and a completed start records the exact Agent and receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures lifecycle_claim_release_rule(ending, &plan)))]
pub fn release_claim<'a, T>(ending: ClaimEnd<'a, T>) -> ClaimRelease<'a, T> {
    match ending {
        ClaimEnd::Retry(delay) => ClaimRelease {
            status: "queued",
            phase: None,
            retry_ms: Some(delay),
            connection: None,
            agent: None,
            receipt: None,
        },
        ClaimEnd::Connection(connection) => ClaimRelease {
            status: "waiting_for_connection",
            phase: None,
            retry_ms: Some(30_000),
            connection: Some(connection),
            agent: None,
            receipt: None,
        },
        ClaimEnd::Success(agent, receipt) => ClaimRelease {
            status: "succeeded",
            phase: Some("agent_startup"),
            retry_ms: None,
            connection: None,
            agent: Some(agent),
            receipt: Some(receipt),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct QuotaGuard {
    pub unallocated: [&'static str; 2],
    pub previous: Option<i64>,
}

// Rule — Retrying a quota refusal matches neither allocated child and the same captured refusal count.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures lifecycle_quota_guard_rule(refusals, &guard)))]
pub fn quota_guard(refusals: Option<u32>) -> QuotaGuard {
    let previous = match refusals {
        Some(count) => Some(i64::from(count)),
        None => None,
    };
    QuotaGuard {
        unallocated: ["sandbox_id", "agent_id"],
        previous,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SandboxBindGuard<'a> {
    pub id: &'a str,
    pub refused_type: &'static str,
    pub required_absence: &'static str,
}

// Rule — Bind the requested Sandbox or repeat it; an unallocated canary cannot enter the ordinary binding arm.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures lifecycle_sandbox_bind_rule(sandbox, &guard)))]
pub fn sandbox_bind_guard(sandbox: &str) -> SandboxBindGuard<'_> {
    SandboxBindGuard {
        id: sandbox,
        refused_type: "array",
        required_absence: "canary_admission",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RepositoryPin<'a, T> {
    Commit(&'a str),
    Public(T),
    Access {
        owner: &'a str,
        commit: &'a str,
        pin: T,
    },
}

/// One value that a pin accepts in a stored field.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PinValue<'a, T> {
    /// The field is missing or null.
    Absent,
    Text(&'a str),
    Stored(T),
}

/// One stored field and the only values that it may hold. A list that holds one of them is another value.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RepositoryField<'a, T> {
    pub path: &'static str,
    pub values: [Option<PinValue<'a, T>>; 2],
}

// Rule — Each repository pin is allowed only on an unallocated operation and under the identity and earlier pins appropriate to that source.
#[cfg_attr(verus_keep_ghost, verus_spec(conditions => ensures lifecycle_repository_guard_rule(pin, conditions@)))]
pub fn repository_guard<T>(pin: RepositoryPin<'_, T>) -> [Option<RepositoryField<'_, T>>; 5] {
    use PinValue::*;
    match pin {
        RepositoryPin::Commit(commit) => [
            Some(RepositoryField {
                path: "sandbox_id",
                values: [Some(Absent), None],
            }),
            Some(RepositoryField {
                path: "repository_commit",
                values: [Some(Absent), Some(Text(commit))],
            }),
            None,
            None,
            None,
        ],
        RepositoryPin::Public(pin) => [
            Some(RepositoryField {
                path: "sandbox_id",
                values: [Some(Absent), None],
            }),
            Some(RepositoryField {
                path: "repository_commit",
                values: [Some(Absent), None],
            }),
            Some(RepositoryField {
                path: "input.behavior",
                values: [
                    Some(Text("repository_choice")),
                    Some(Text("public_repository")),
                ],
            }),
            Some(RepositoryField {
                path: "repository_access_pin",
                values: [Some(Absent), None],
            }),
            Some(RepositoryField {
                path: "public_repository",
                values: [Some(Absent), Some(Stored(pin))],
            }),
        ],
        RepositoryPin::Access { owner, commit, pin } => [
            Some(RepositoryField {
                path: "owner",
                values: [Some(Text(owner)), None],
            }),
            Some(RepositoryField {
                path: "sandbox_id",
                values: [Some(Absent), None],
            }),
            Some(RepositoryField {
                path: "public_repository",
                values: [Some(Absent), None],
            }),
            Some(RepositoryField {
                path: "repository_access_pin",
                values: [Some(Absent), Some(Stored(pin))],
            }),
            Some(RepositoryField {
                path: "repository_commit",
                values: [Some(Absent), Some(Text(commit))],
            }),
        ],
    }
}
