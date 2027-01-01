use super::waiting_rules::{claimable_rule, queue_ended_rule};

verus! {
    pub open spec fn discovery_limit_rule(limit: u16, most: usize, allowed: bool) -> bool {
        allowed <==> limit as int <= most as int
    }

    pub open spec fn open_stop_rule(work: Waiting, open: bool) -> bool {
        open <==> work.kind is Interrupt && !work.dispatched
    }

    pub open spec fn open_followup_rule(work: Waiting, now: Option<u64>, open: bool) -> bool {
        open <==> work.kind is Followup && claimable_rule(work, now, true) && queue_ended_rule(work.deadline, now, false)
    }

    pub open spec fn deferable_rule(work: Waiting, target_turn: Option<u64>, now: Option<u64>, leaves: bool) -> bool {
        leaves <==> {
            ||| work.dispatched
            ||| work.kind is Followup && claimable_rule(work, now, true) && queue_ended_rule(work.deadline, now, false)
            ||| work.kind is Interrupt && target_turn is Some && claimable_rule(work, now, true)
        }
    }

    pub open spec fn waits_for_turn_rule(work: Waiting, first_message: bool, waits: bool) -> bool {
        waits <==> !work.dispatched && (work.kind is Followup || work.kind is Interrupt || first_message)
    }

    pub open spec fn needs_head_rule(work: Waiting, recheck: u128, now: Option<u64>, read: bool) -> bool {
        read <==> (work.dispatched && 0 < recheck) || (work.kind is Followup && claimable_rule(work, now, true) && queue_ended_rule(work.deadline, now, false))
    }

    pub open spec fn reads_heads_rule(agents: usize, recheck: u128, owned: bool, read: bool) -> bool {
        read <==> 0 < agents && (0 < recheck || owned)
    }

    pub open spec fn running_turn_holds_rule(head: TurnHead<'_>, agent: &str, admitted_at: u64, holds: bool) -> bool {
        holds <==> {
            &&& head.agent@ == agent@
            &&& head.state is Working
            &&& head.generation is Some && 0 < head.generation->Some_0
            &&& head.active_turn is Some && 0 < head.active_turn->Some_0 <= head.last_sequence
            &&& admitted_at <= head.last_sequence
        }
    }

    pub open spec fn idle_head_holds_rule(head: TurnHead<'_>, unowned: bool, other_member: Option<bool>, holds: bool) -> bool {
        holds <==> !(head.state is Ended) && head.active_turn is None && unowned && other_member == Some(true)
    }
}
