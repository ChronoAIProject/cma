//! Decide how one Agent work step goes on in the transaction of its publication.
use crate::work_publication::rules::FenceFailure;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// How a publication that was rebuilt on its parents goes on.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebuildStep {
    /// Hold the observed parents first.
    Hold,
    Publish,
    /// The Agent or a parent changed. The worker makes a new proposal.
    Stale,
}

/// How a publication goes on that may add a cleanup debt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObligationStep {
    /// Hold the Sandbox of the new debt first.
    Hold,
    Publish,
    Refuse,
}

/// The proved history of a log without segments.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ProvedLog<T> {
    pub entries: u64,
    pub last: Option<T>,
    /// The last entry of a complete scan.
    pub scanned: Option<T>,
}

/// The log before a publication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PriorLog<T> {
    pub entries: u64,
    pub last: Option<T>,
    /// The entry that the clock of a reconnection continues.
    pub head: Option<T>,
}

/// Which evidence judges a publication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublicationCheck<P> {
    /// An observed Open with its proof.
    Prepared(P),
    /// A step without a runtime receipt, with its Sandbox.
    WithSandbox,
    Ordinary,
}

// Rule — A rebuilt publication needs the expected Agent revision before it holds its parents, and continues only while they are held.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures rebuilt_step_rule(revision, expected, held, step)))]
pub fn rebuild_step(revision: u64, expected: u64, held: Option<bool>) -> RebuildStep {
    if revision != expected {
        return RebuildStep::Stale;
    }
    match held {
        None => RebuildStep::Hold,
        Some(true) => RebuildStep::Publish,
        Some(false) => RebuildStep::Stale,
    }
}

// Rule — A staged log is not selected again. Another publication offers its observed parents until nothing was selected for it.
#[cfg_attr(verus_keep_ghost, verus_spec(offer => ensures adoption_offer_rule(staged, unselected, observed, offer)))]
pub fn adoption_offer<P>(staged: bool, unselected: bool, observed: Option<P>) -> Option<Option<P>> {
    if staged {
        None
    } else if unselected {
        Some(None)
    } else {
        Some(observed)
    }
}

// Rule — An entry is added when the earlier list does not keep it.
#[cfg_attr(verus_keep_ghost, verus_spec(adds =>
    requires
        forall |entry: &'a T| #[trigger] kept.requires((entry,)),
        crate::rules::answers_once_always(kept),
    ensures added_entry_rule(next, kept, adds),
))]
pub fn adds_entry<'a, T, F: Fn(&'a T) -> bool>(next: &'a [T], kept: F) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= next.len(),
            forall |entry: &'a T| #[trigger] kept.requires((entry,)),
            crate::rules::answers_once_always(kept),
            forall |i: int| 0 <= i < index ==> kept.ensures((&#[trigger] next@[i],), true),
        decreases next.len() - index
    ))]
    while index < next.len() {
        if !kept(&next[index]) {
            return true;
        }
        index += 1;
    }
    false
}

// Rule — A new cleanup debt needs its Sandbox held, and is refused without it. Another publication holds nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures obligation_step_rule(adds, held, step)))]
pub fn obligation_step(adds: bool, held: Option<bool>) -> ObligationStep {
    if !adds {
        return ObligationStep::Publish;
    }
    match held {
        None => ObligationStep::Hold,
        Some(true) => ObligationStep::Publish,
        Some(false) => ObligationStep::Refuse,
    }
}

// Rule — A hold with an unknown result is reported as unavailable. Every other driver error keeps its labels for the transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(failure =>
    requires unknown ==> unavailable.requires((error,)),
        unavailable_answers_once(unknown, error, unavailable),
    ensures obligation_failure_rule(unknown, error, unavailable, failure),
))]
pub fn obligation_failure<D, E, F: FnOnce(E) -> D>(
    unknown: bool,
    error: E,
    unavailable: F,
) -> FenceFailure<D, E> {
    if unknown {
        FenceFailure::Domain(unavailable(error))
    } else {
        FenceFailure::Driver(error)
    }
}

// Rule — A log on segments counts from its Agent and ends with the recorded entry. Another log counts its proved history, and a reconnection also continues the last scanned entry.
#[cfg_attr(verus_keep_ghost, verus_spec(prior => ensures prior_log_rule(agent, recorded, proved, prior)))]
pub fn prior_log<T: Copy>(
    agent: u64,
    recorded: Option<Option<T>>,
    proved: Option<ProvedLog<T>>,
) -> PriorLog<T> {
    match (recorded, proved) {
        (Some(last), _) => PriorLog {
            entries: agent,
            last,
            head: last,
        },
        (None, Some(proved)) => PriorLog {
            entries: proved.entries,
            last: proved.last,
            head: match proved.last {
                Some(last) => Some(last),
                None => proved.scanned,
            },
        },
        (None, None) => PriorLog {
            entries: agent,
            last: None,
            head: None,
        },
    }
}

// Rule — An observed Open is judged by its proof, also when it has no runtime receipt. Another step without a receipt is judged with its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(check => ensures publication_check_rule(prepared, without_receipt, check)))]
pub fn publication_check<P>(prepared: Option<P>, without_receipt: bool) -> PublicationCheck<P> {
    match prepared {
        Some(prepared) => PublicationCheck::Prepared(prepared),
        None => {
            if without_receipt {
                PublicationCheck::WithSandbox
            } else {
                PublicationCheck::Ordinary
            }
        }
    }
}
