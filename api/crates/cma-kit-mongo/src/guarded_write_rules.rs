//! Plain conditions and outcomes for guarded lifecycle writes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("guarded_write_rules_spec.rs");

/// The lease predicate required in an atomic lifecycle update.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleLeasePredicate {
    Exact {
        fence: i64,
        scalar_types: [&'static str; 2],
    },
    Vacant {
        envelope_types: [&'static str; 2],
    },
}

/// All mandatory lifecycle predicates alongside the caller's additional condition.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LifecycleWriteFilter<'a, P> {
    pub id: &'a str,
    pub status: &'a str,
    pub nonterminal: [&'a str; 3],
    pub additional: Option<P>,
    pub status_type: &'static str,
    pub lease: LifecycleLeasePredicate,
}

/// Rule — Require the supplied record and nonterminal string status, the caller predicate,
/// and either the exact integer fence or a missing or null lease in the same write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    lifecycle_write_filter_result(id, status, terminal, expected_fence, additional, result),
))]
pub fn lifecycle_write_filter<'a, P>(
    id: &'a str,
    status: &'a str,
    terminal: [&'a str; 3],
    expected_fence: Option<i64>,
    additional: Option<P>,
) -> LifecycleWriteFilter<'a, P> {
    let lease = match expected_fence {
        Some(fence) => LifecycleLeasePredicate::Exact {
            fence,
            scalar_types: ["int", "long"],
        },
        None => LifecycleLeasePredicate::Vacant {
            envelope_types: ["missing", "null"],
        },
    };
    LifecycleWriteFilter {
        id,
        status,
        nonterminal: terminal,
        additional,
        status_type: "string",
        lease,
    }
}

/// Whether an already-read fence can authorize a new write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleFenceRead {
    Current,
    Superseded,
    Stale,
}

/// Rule — A missing row and a row without custody both supersede the request. A present
/// fence differs from the expected fence only when it is stale.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_write_fence_result(observed, expected, result)))]
pub fn lifecycle_write_fence(
    observed: Option<Option<i64>>,
    expected: Option<i64>,
) -> LifecycleFenceRead {
    match observed {
        Some(Some(fence)) if expected == Some(fence) => LifecycleFenceRead::Current,
        Some(Some(_)) => LifecycleFenceRead::Stale,
        _ => LifecycleFenceRead::Superseded,
    }
}

/// The exact bounded successor for a preemption write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LifecyclePreemption {
    pub current: Option<i64>,
    pub next: i64,
    pub create_set: bool,
}

/// Rule — Preserve the exact compare-and-swap predecessor, advance its fence once with
/// checked arithmetic, and create the mutation set only when absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    lifecycle_preemption_result(current, has_set, result),
))]
pub fn lifecycle_preemption(current: Option<i64>, has_set: bool) -> Option<LifecyclePreemption> {
    let prior = match current {
        Some(fence) => fence,
        None => 0,
    };
    let next = prior.checked_add(1)?;
    Some(LifecyclePreemption {
        current,
        next,
        create_set: !has_set,
    })
}
