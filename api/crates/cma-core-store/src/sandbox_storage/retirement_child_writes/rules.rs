//! Pure decisions of the child writes that a retirement fences.

use cma_kit_mongo::{guarded::TransitionOutcome, transactions::CommitResolution};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use runtime_proofs::*;

mod runtime_proofs {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($step:tt)*) => {};
    }
    pub(super) use proof;
}

/// Rule — A child insertion has five attempts.
#[cfg_attr(verus_keep_ghost, verus_spec(runs => ensures child_insert_attempt_rule(attempt, runs)))]
pub fn child_insert_attempt(attempt: usize) -> bool {
    attempt < 5
}

/// How one insertion ended. `Fenced` means that the parent refused new work.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ChildInsertEnd<E> {
    Fenced,
    Failed {
        retryable: bool,
        duplicate: bool,
        error: E,
    },
    Sent(CommitResolution<E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ChildInsertStep<R, E> {
    Finished(Result<(), R>),
    Unavailable(E),
    Again,
}

/// Rule — Only a confirmed commit stores the child. A fenced parent is a conflict. A retryable failure or commit runs again, before a duplicate key is reported. Every other failure is unavailable with its own error.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures child_insert_step_rule(end, conflict, taken, step)))]
pub fn child_insert_step<R, E>(
    end: ChildInsertEnd<E>,
    conflict: R,
    taken: R,
) -> ChildInsertStep<R, E> {
    match end {
        ChildInsertEnd::Fenced => ChildInsertStep::Finished(Err(conflict)),
        ChildInsertEnd::Failed {
            retryable,
            duplicate,
            error,
        } => {
            if retryable {
                ChildInsertStep::Again
            } else if duplicate {
                ChildInsertStep::Finished(Err(taken))
            } else {
                ChildInsertStep::Unavailable(error)
            }
        }
        ChildInsertEnd::Sent(CommitResolution::Committed) => ChildInsertStep::Finished(Ok(())),
        ChildInsertEnd::Sent(CommitResolution::Retry(_)) => ChildInsertStep::Again,
        ChildInsertEnd::Sent(
            CommitResolution::Unknown(error) | CommitResolution::Failed(error),
        ) => ChildInsertStep::Unavailable(error),
    }
}

/// The names and values of one Agent settlement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ChildSettlementPlan {
    pub status: &'static str,
    pub lease_operation: &'static str,
    pub lease_fence: (&'static str, i64),
    pub update: (&'static str, &'static str),
    pub operation: &'static str,
    pub fence: (&'static str, i64),
    pub generation: (&'static str, i64),
}

/// Rule — A deleted Agent keeps its lease with the final fence. Its settled operation records the lease's operation, the same fence and the Agent's revision.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures child_settlement_plan_rule(fence, revision, plan)))]
pub fn child_settlement_plan(fence: i64, revision: i64) -> ChildSettlementPlan {
    ChildSettlementPlan {
        status: "deleted",
        lease_operation: "op_id",
        lease_fence: ("op_fence", fence),
        update: ("$set", "agent_settled_operation"),
        operation: "operation_id",
        fence: ("op_fence", fence),
        generation: ("observation_generation", revision),
    }
}

/// Rule — Only an applied write settles the Agent. A stale fence and a newer record are a conflict, and a failed write keeps its own error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures child_settlement_result_rule(outcome, conflict, result)))]
pub fn child_settlement_result<R>(
    outcome: Result<TransitionOutcome, R>,
    conflict: R,
) -> Result<(), R> {
    match outcome {
        Ok(TransitionOutcome::Applied) => Ok(()),
        Ok(TransitionOutcome::StaleFence | TransitionOutcome::Superseded) => Err(conflict),
        Err(error) => Err(error),
    }
}

/// Rule — An item is added when it differs from every previous item, in the order of comparison previous and next. The comparison has one answer for each pair.
#[cfg_attr(verus_keep_ghost, verus_spec(added =>
    requires forall |left: &T, right: &T| #[trigger] same.requires((left, right)), one_answer(same),
    ensures adds_item_rule(previous@, next@, same, added)
))]
pub fn adds_item<T, F: Fn(&T, &T) -> bool>(previous: &[T], next: &[T], same: F) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= next.len(), one_answer(same),
            forall |left: &T, right: &T| #[trigger] same.requires((left, right)),
            forall |i: int| 0 <= i < index ==> #[trigger] known_item(previous@, next@, same, i),
        decreases next.len() - index
    ))]
    while index < next.len() {
        let mut known = false;
        let mut seen = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant seen <= previous.len(), index < next.len(),
                forall |left: &T, right: &T| #[trigger] same.requires((left, right)),
                known ==> known_item(previous@, next@, same, index as int),
                !known ==> forall |j: int| 0 <= j < seen ==> #[trigger] same.ensures((&previous@[j], &next@[index as int]), false),
            decreases previous.len() - seen
        ))]
        while seen < previous.len() && !known {
            known = same(&previous[seen], &next[index]);
            seen += 1;
        }
        if !known {
            proof! {
                assert(added_item(previous@, next@, same, index as int));
                if known_item(previous@, next@, same, index as int) {
                    let j = choose |j: int| 0 <= j < previous.len() && #[trigger] same.ensures((&previous@[j], &next@[index as int]), true);
                    assert(same.ensures((&previous@[j], &next@[index as int]), false));
                }
            }
            return true;
        }
        index += 1;
    }
    proof! {
        assert forall |i: int| 0 <= i < next.len() implies !added_item(previous@, next@, same, i) by {
            assert(known_item(previous@, next@, same, i));
            if added_item(previous@, next@, same, i) {
                let j = choose |j: int| 0 <= j < previous.len() && #[trigger] same.ensures((&previous@[j], &next@[i]), true);
                assert(same.ensures((&previous@[j], &next@[i]), false));
            }
        }
    }
    false
}
