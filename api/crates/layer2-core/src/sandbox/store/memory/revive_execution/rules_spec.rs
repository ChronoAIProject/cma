verus! {

pub open spec fn revive_reservation_result(
    operation: &str, generation: u64, reservation: Option<(&str, u64)>, accepted: bool,
) -> bool {
    accepted <==> match reservation {
        Some((recorded, reserved)) => (recorded@, reserved) == (operation@, generation),
        None => false,
    }
}

pub open spec fn blocks_revive_rollback(agent: RollbackAgent<'_>) -> bool {
    match agent.status {
        AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval => true,
        AgentStatus::Starting => agent.active_turn is Some || agent.has_turn_timeout,
        _ => false,
    }
}

pub open spec fn paused_prefix(agents: Seq<RollbackAgent<'_>>, end: nat) -> nat
    decreases end
{
    if 0 < end <= agents.len() {
        paused_prefix(agents, (end - 1) as nat) + if agents[(end - 1) as int].status is Paused { 1nat } else { 0nat }
    } else {
        0
    }
}

pub open spec fn paused_row_allowed(
    owner: &str, agents: Seq<RollbackAgent<'_>>, limit: usize, index: int,
) -> bool {
    agents[index].status is Paused ==> paused_prefix(agents, index as nat) < limit
        && agents[index].owner@ == owner@
}

pub open spec fn revive_roster_result(
    owner: &str, agents: &[RollbackAgent<'_>], limit: usize, result: RollbackRoster,
) -> bool {
    if exists |i: int| 0 <= i < agents.len() && blocks_revive_rollback(#[trigger] agents@[i]) {
        result is Active
    } else {
        match result {
            RollbackRoster::Active => false,
            RollbackRoster::Eligible =>
                forall |i: int| 0 <= i < agents.len() ==> #[trigger] paused_row_allowed(owner, agents@, limit, i),
            RollbackRoster::ForeignPaused(index) | RollbackRoster::TooManyPaused(index) => {
                let i = index as int;
                0 <= i < agents.len() && agents@[i].status is Paused
                    && (forall |j: int| 0 <= j < i ==> #[trigger] paused_row_allowed(owner, agents@, limit, j))
                    && if result is TooManyPaused {
                        paused_prefix(agents@, i as nat) >= limit
                    } else {
                        paused_prefix(agents@, i as nat) < limit && agents@[i].owner@ != owner@
                    }
            },
        }
    }
}

}
