use cma_core_store::agent_log_segments::conversation::rules::InstalledCheckpoint;
use cma_core_store::conversation_publication::rules::*;
use vstd::prelude::*;

verus! {

fn check_turn_step() {
    let start = TurnProgress { admitted: false, paid: false, accepted: None };
    let admitted = TurnProgress { admitted: true, paid: false, accepted: None };
    let paid = TurnProgress { admitted: true, paid: true, accepted: None };
    let taken = TurnProgress { admitted: true, paid: true, accepted: Some(true) };
    let late = TurnProgress { admitted: true, paid: true, accepted: Some(false) };
    let first = turn_step(false, true, start);
    let settles = turn_step(true, true, start);
    let pays = turn_step(false, true, admitted);
    assert(first is Admit && settles is Pay && pays is Pay);
    let asks = turn_step(false, true, paid);
    let plain = turn_step(false, false, paid);
    let binds = turn_step(false, true, taken);
    let ends = turn_step(false, true, late);
    assert(asks is Ask && plain is Bind && binds is Bind && ends is End); // checks turn_step_rule with check_turn_step in conversation_publication::only_an_observed_refusal_ends_a_write
}

fn check_context_boundary() {
    let asks = context_boundary(true, None);
    let waits = context_boundary(true, Some(true));
    let free = context_boundary(true, Some(false));
    let other = context_boundary(false, None);
    assert(asks is ReadCommands && waits is Conflict && free is Open && other is Open); // checks context_boundary_rule with check_context_boundary in conversation_publication::a_new_context_waits_for_every_command
}

fn check_unsettled_commands() {
    let query = unsettled_commands();
    let done = query.settled[0];
    let stopped = query.settled[3];
    assert(query.agent@ == "agent_id"@ && query.status@ == "status"@ && query.settled[1]@ == "failed"@);
    assert(done@ == "completed"@ && query.settled[2]@ == "cancelled"@ && stopped@ == "interrupted"@); // checks unsettled_commands_rule with check_unsettled_commands in conversation_publication::four_statuses_settle_a_command
}

fn check_legacy_plan() {
    let carried = legacy_plan(InstalledCheckpoint::Carried);
    let live = legacy_plan(InstalledCheckpoint::Live);
    let settled = legacy_plan(InstalledCheckpoint::Settlement);
    assert(carried.carries && !carried.head_only && !live.carries && !live.head_only);
    assert(settled.head_only && !settled.carries); // checks legacy_plan_rule with check_legacy_plan in conversation_publication::only_a_settlement_reads_the_head_alone
}

}
