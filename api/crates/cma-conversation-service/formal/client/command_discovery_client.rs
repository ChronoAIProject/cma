use cma_conversation_service::agent_command_worker::discovery_rules::{
    deferable, discovery_limit, idle_head_holds, needs_head, open_followup, open_stop, reads_heads, running_turn_holds,
    waits_for_turn, HeadState, TurnHead,
};
use cma_conversation_service::agent_command_worker::waiting_rules::{Waiting, WorkKind, WorkLease, WorkState};
use vstd::prelude::*;

verus! {
    pub fn waiting(kind: WorkKind, lease: WorkLease, deadline: Option<u64>) -> (work: Waiting)
        ensures work == (Waiting { kind, state: WorkState::Queued, dispatched: false, lease, deadline }),
    {
        Waiting { kind, state: WorkState::Queued, dispatched: false, lease, deadline }
    }

    pub fn a_page_fits_one_read_of_heads() {
        let full = discovery_limit(50, 50);
        let wide = discovery_limit(51, 50);
        assert(full && !wide); // checks discovery_limit_rule with command_discovery_client::a_page_fits_one_read_of_heads in command_worker_rules::a_page_fits_one_read_of_heads
    }

    pub fn a_stop_is_open_until_its_dispatch(lease: WorkLease) {
        let stop = waiting(WorkKind::Interrupt, lease, None);
        let open = open_stop(stop);
        let bound = open_stop(Waiting { dispatched: true, ..stop });
        let message = open_stop(waiting(WorkKind::Followup, lease, None));
        assert(open && !bound && !message); // checks open_stop_rule with command_discovery_client::a_stop_is_open_until_its_dispatch in command_worker_rules::a_stop_is_open_until_its_dispatch
    }

    pub fn a_followup_is_open_while_it_can_be_claimed() {
        let followup = waiting(WorkKind::Followup, WorkLease::Free, Some(100));
        let open = open_followup(followup, Some(99));
        let late = open_followup(followup, Some(100));
        let leased = open_followup(waiting(WorkKind::Followup, WorkLease::Until(Some(60)), Some(100)), Some(50));
        let stop = open_followup(waiting(WorkKind::Interrupt, WorkLease::Free, Some(100)), Some(99));
        assert(open && !late && !leased && !stop); // checks open_followup_rule with command_discovery_client::a_followup_is_open_while_it_can_be_claimed in command_worker_rules::a_followup_is_open_while_it_can_be_claimed
    }

    pub fn another_owner_keeps_its_work(turn: u64) {
        let stop = waiting(WorkKind::Interrupt, WorkLease::Free, Some(100));
        let targeted = deferable(stop, Some(turn), Some(100));
        let untargeted = deferable(stop, None, Some(50));
        let followup = deferable(waiting(WorkKind::Followup, WorkLease::Free, Some(100)), None, Some(50));
        let late = deferable(waiting(WorkKind::Followup, WorkLease::Free, Some(100)), None, Some(100));
        let other = deferable(waiting(WorkKind::Other, WorkLease::Free, Some(100)), Some(turn), Some(50));
        let bound = deferable(Waiting { dispatched: true, ..stop }, None, Some(50));
        assert(targeted && !untargeted && followup && !late && !other && bound); // checks deferable_rule with command_discovery_client::another_owner_keeps_its_work in command_worker_rules::another_owner_keeps_its_work
    }

    pub fn a_person_waits_for_a_turn(first: bool, lease: WorkLease) {
        let other = waits_for_turn(waiting(WorkKind::Other, lease, None), first);
        let stop = waits_for_turn(waiting(WorkKind::Interrupt, lease, None), first);
        let bound = waits_for_turn(Waiting { dispatched: true, ..waiting(WorkKind::Followup, lease, None) }, first);
        assert(other == first && stop && !bound); // checks waits_for_turn_rule with command_discovery_client::a_person_waits_for_a_turn in command_worker_rules::a_person_waits_for_a_turn
    }

    pub fn a_head_serves_followups_and_spaced_rechecks(lease: WorkLease) {
        let bound = Waiting { dispatched: true, ..waiting(WorkKind::Other, lease, Some(100)) };
        let spaced = needs_head(bound, 1, Some(50));
        let every_time = needs_head(bound, 0, Some(50));
        let followup = needs_head(waiting(WorkKind::Followup, WorkLease::Free, Some(100)), 0, Some(50));
        let other = needs_head(waiting(WorkKind::Other, lease, Some(100)), 1, Some(50));
        assert(spaced && !every_time && followup && !other); // checks needs_head_rule with command_discovery_client::a_head_serves_followups_and_spaced_rechecks in command_worker_rules::a_head_serves_followups_and_spaced_rechecks
    }

    pub fn heads_are_read_for_a_use(owned: bool) {
        let nobody = reads_heads(0, 1, owned);
        let spaced = reads_heads(1, 1, owned);
        let every_time = reads_heads(1, 0, owned);
        assert(!nobody && spaced && every_time == owned); // checks reads_heads_rule with command_discovery_client::heads_are_read_for_a_use in command_worker_rules::heads_are_read_for_a_use
    }

    pub fn a_covered_running_turn_holds_followups(agent: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let head = TurnHead { agent, state: HeadState::Working, generation: Some(1), last_sequence: 9, active_turn: Some(9) };
        let held = running_turn_holds(head, agent, 9);
        let newer = running_turn_holds(head, agent, 10);
        let uncovered = running_turn_holds(TurnHead { active_turn: Some(10), ..head }, agent, 9);
        let unstarted = running_turn_holds(TurnHead { active_turn: None, ..head }, agent, 9);
        let unknown = running_turn_holds(TurnHead { generation: Some(0), ..head }, agent, 9);
        let idle = running_turn_holds(TurnHead { state: HeadState::Live, ..head }, agent, 9);
        let other = running_turn_holds(TurnHead { agent: "a", ..head }, "b", 9);
        assert(held && !newer && !uncovered && !unstarted && !unknown && !idle && !other); // checks running_turn_holds_rule with command_discovery_client::a_covered_running_turn_holds_followups in command_worker_rules::a_covered_running_turn_holds_followups
    }

    pub fn an_idle_agent_goes_to_its_preferred_member(agent: &str, other_member: bool) {
        let head = TurnHead { agent, state: HeadState::Live, generation: None, last_sequence: 9, active_turn: None };
        let preferred = idle_head_holds(head, true, Some(other_member));
        let unknown = idle_head_holds(head, true, None);
        let owned = idle_head_holds(head, false, Some(other_member));
        let working = idle_head_holds(TurnHead { active_turn: Some(3), ..head }, true, Some(other_member));
        let ended = idle_head_holds(TurnHead { state: HeadState::Ended, ..head }, true, Some(other_member));
        assert(preferred == other_member && !unknown && !owned && !working && !ended); // checks idle_head_holds_rule with command_discovery_client::an_idle_agent_goes_to_its_preferred_member in command_worker_rules::an_idle_agent_goes_to_its_preferred_member
    }
}
