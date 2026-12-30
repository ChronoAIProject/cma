use cma_sandbox_domain::status::AgentStatus;
use layer2_core::sandbox::store::revive_terminal_rules::*;

verus! {

pub fn check_revive_reservation(operation: &str, generation: u64, recorded: &str, reserved: u64) {
    let accepted = revive_reservation_matches(operation, generation, Some((recorded, reserved)));
    assert(accepted <==> recorded@ == operation@ && reserved == generation); // checks revive_reservation_result with check_revive_reservation in revive_rollback_reservation_and_roster_require_exact_admission
    let absent = revive_reservation_matches(operation, generation, None);
    assert(!absent);
    let exact = revive_reservation_matches("revive-2", 8, Some(("revive-2", 8)));
    assert(exact);
    let predecessor = revive_reservation_matches("revive-2", 8, Some(("revive-1", 8)));
    assert(!predecessor);
}

pub fn check_revive_roster() {
    let paused = RollbackAgent {
        status: AgentStatus::Paused, owner: "parent", active_turn: None, has_turn_timeout: false,
    };
    let foreign = RollbackAgent { owner: "foreign", ..paused };
    let starting = RollbackAgent { status: AgentStatus::Starting, ..paused };
    let timed = RollbackAgent { has_turn_timeout: true, ..starting };
    let active = revive_rollback_roster("parent", &[foreign, timed], 0);
    assert(active is Active); // checks revive_roster_result with check_revive_roster in revive_rollback_reservation_and_roster_require_exact_admission
    reveal_with_fuel(paused_prefix, 4);
    let quiet = [starting, paused];
    let eligible = revive_rollback_roster("parent", &quiet, 1);
    assert(quiet@.len() == 2 && quiet@[0] == starting && quiet@[1] == paused);
    assert forall |i: int| 0 <= i < quiet@.len() implies !blocks_revive_rollback(#[trigger] quiet@[i]) by {};
    assert(eligible is Eligible);
    let capped = [paused, foreign];
    let excess = revive_rollback_roster("parent", &capped, 1);
    assert(capped@.len() == 2 && capped@[0] == paused && capped@[1] == foreign);
    assert forall |i: int| 0 <= i < capped@.len() implies !blocks_revive_rollback(#[trigger] capped@[i]) by {};
    assert(paused_prefix(capped@, 0) == 0 && paused_prefix(capped@, 1) == 1);
    assert(capped@[0].owner@ == "parent"@ && capped@[1].status is Paused);
    assert(paused_row_allowed("parent", capped@, 1, 0));
    assert(!paused_row_allowed("parent", capped@, 1, 1));
    assert(excess == RollbackRoster::TooManyPaused(1));
    let wrong = [foreign, paused];
    let wrong_owner = revive_rollback_roster("parent", &wrong, 1);
    assert(wrong@.len() == 2 && wrong@[0] == foreign && wrong@[1] == paused);
    assert forall |i: int| 0 <= i < wrong@.len() implies !blocks_revive_rollback(#[trigger] wrong@[i]) by {};
    assert(paused_prefix(wrong@, 0) == 0 && paused_prefix(wrong@, 1) == 1);
    assert(!paused_row_allowed("parent", wrong@, 1, 0));
    assert(wrong_owner == RollbackRoster::ForeignPaused(0));
}

}
