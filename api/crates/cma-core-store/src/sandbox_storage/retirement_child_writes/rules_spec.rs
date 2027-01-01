use vstd::prelude::proof;

verus! {
    pub open spec fn child_insert_attempt_rule(attempt: usize, runs: bool) -> bool {
        runs <==> attempt < 5
    }

    pub open spec fn child_insert_step_rule<R, E>(
        end: ChildInsertEnd<E>, conflict: R, taken: R, step: ChildInsertStep<R, E>,
    ) -> bool {
        match end {
            ChildInsertEnd::Fenced => step == ChildInsertStep::<R, E>::Finished(Err(conflict)),
            ChildInsertEnd::Failed { retryable, duplicate, error } => match step {
                ChildInsertStep::Again => retryable,
                ChildInsertStep::Finished(result) => !retryable && duplicate && result == Err::<(), R>(taken),
                ChildInsertStep::Unavailable(reported) => !retryable && !duplicate && reported == error,
            },
            ChildInsertEnd::Sent(resolution) => match step {
                ChildInsertStep::Again => resolution is Retry,
                ChildInsertStep::Finished(result) => resolution is Committed && result == Ok::<(), R>(()),
                ChildInsertStep::Unavailable(reported) => resolution == CommitResolution::Unknown(reported)
                    || resolution == CommitResolution::Failed(reported),
            },
        }
    }

    pub open spec fn child_settlement_plan_rule(fence: i64, revision: i64, plan: ChildSettlementPlan) -> bool {
        &&& plan.status@ == "deleted"@
        &&& plan.lease_operation@ == "op_id"@
        &&& plan.lease_fence.0@ == "op_fence"@ && plan.lease_fence.1 == fence
        &&& plan.update.0@ == "$set"@ && plan.update.1@ == "agent_settled_operation"@
        &&& plan.operation@ == "operation_id"@
        &&& plan.fence.0@ == "op_fence"@ && plan.fence.1 == fence
        &&& plan.generation.0@ == "observation_generation"@ && plan.generation.1 == revision
    }

    pub open spec fn child_settlement_result_rule<R>(
        outcome: Result<TransitionOutcome, R>, conflict: R, result: Result<(), R>,
    ) -> bool {
        match outcome {
            Ok(written) => if written is Applied {
                result == Ok::<(), R>(())
            } else {
                result == Err::<(), R>(conflict)
            },
            Err(error) => result == Err::<(), R>(error),
        }
    }

    /// The comparison never gives both answers for the same pair.
    #[verifier::prophetic]
    pub open spec fn one_answer<T, F: Fn(&T, &T) -> bool>(same: F) -> bool {
        forall|left: &T, right: &T| !(#[trigger] same.ensures((left, right), true) && #[trigger] same.ensures((left, right), false))
    }

    /// The comparison calls this next item equal to a previous one.
    #[verifier::prophetic]
    pub open spec fn known_item<T, F: Fn(&T, &T) -> bool>(previous: Seq<T>, next: Seq<T>, same: F, i: int) -> bool {
        exists|j: int| 0 <= j < previous.len() && #[trigger] same.ensures((&previous[j], &next[i]), true)
    }

    /// The comparison calls this next item different from every previous one.
    #[verifier::prophetic]
    pub open spec fn added_item<T, F: Fn(&T, &T) -> bool>(previous: Seq<T>, next: Seq<T>, same: F, i: int) -> bool {
        forall|j: int| 0 <= j < previous.len() ==> #[trigger] same.ensures((&previous[j], &next[i]), false)
    }

    #[verifier::prophetic]
    pub open spec fn adds_item_rule<T, F: Fn(&T, &T) -> bool>(previous: Seq<T>, next: Seq<T>, same: F, added: bool) -> bool {
        if added {
            exists|i: int| 0 <= i < next.len() && #[trigger] added_item(previous, next, same, i) && !known_item(previous, next, same, i)
        } else {
            forall|i: int| 0 <= i < next.len() ==> #[trigger] known_item(previous, next, same, i) && !added_item(previous, next, same, i)
        }
    }
}
