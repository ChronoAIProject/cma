verus! {

pub open spec fn initial_claim_lease_rule(
    status: AgentStatus, lease: Option<InitialLease>, operation_fence: u64, result: bool,
) -> bool {
    result <==> status is Starting && operation_fence == 1
        && (lease matches Some(value) && value.kind is StartAgent && value.phase is Executing
            && (value.fence, value.origin) == (1u64, 1u64))
}

pub open spec fn initial_claim_state_rule(work: &InitialWork, result: bool) -> bool {
    let counts = seq![
        work.attempts as nat, work.cleanup_debt as nat, work.receipts as nat,
        work.live_skills as nat, work.worktree_recoveries as nat, work.queued_messages as nat,
    ];
    let occupied = seq![
        work.cleanup_not_before, work.original_open, work.resolved_skills, work.warm_conversation,
        work.pre_restart_command, work.requested_stop, work.failed, work.ready, work.conversation,
        work.runtime_generation, work.conversation_operation, work.active_turn, work.turn_timeout,
    ];
    result <==> counts =~= Seq::new(6, |_i: int| 0nat) && !occupied.contains(true)
}

pub open spec fn initial_claim_history_rule(
    next_fence: Option<i64>, explicit_null: bool, receipts: Option<usize>,
    cleanup_debt: Option<usize>, result: bool,
) -> bool {
    result <==> explicit_null
        && (next_fence, receipts, cleanup_debt) == (Some(1i64), Some(0usize), Some(0usize))
}

pub open spec fn initial_claim_unused_rule(
    status: AgentStatus, lease: Option<InitialLease>, operation_fence: u64, work: &InitialWork, result: bool,
) -> bool {
    result <==> (initial_claim_lease_rule(status, lease, operation_fence, true)
        && initial_claim_state_rule(work, true))
}

#[verifier::prophetic]
pub open spec fn initial_claim_qualifies_rule<P, U: FnOnce() -> bool, R: FnOnce(P) -> bool>(
    previous: Option<P>, unused: U, retained: R, result: bool,
) -> bool {
    match previous {
        None => !result,
        Some(row) => exists |free: bool| #[trigger] unused.ensures((), free)
            && if free { retained.ensures((row,), result) } else { !result },
    }
}

// Both claims are asked only behind a previous row, the retained one only after an unused one. Each has one answer.
#[verifier::prophetic]
pub open spec fn initial_claim_answers<P, U: FnOnce() -> bool, R: FnOnce(P) -> bool>(previous: Option<P>, unused: U, retained: R) -> bool {
    match previous {
        None => true,
        Some(row) => unused.requires(()) && !(unused.ensures((), true) && unused.ensures((), false))
            && (unused.ensures((), true) ==> retained.requires((row,))
                && !(retained.ensures((row,), true) && retained.ensures((row,), false))),
    }
}

}
