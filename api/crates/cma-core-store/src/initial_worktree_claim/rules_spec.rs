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

}
