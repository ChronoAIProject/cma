mod revive_terminal_cases {
use vstd::prelude::*;

use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::AgentStatus;
use layer2_core::sandbox::store::revive_terminal_rules::*;

verus! {

pub fn check_revive_reservation(operation: &str, generation: u64, recorded: &str, reserved: u64) {
    let accepted = revive_reservation_matches(operation, generation, Some((recorded, reserved)));
    assert(accepted <==> recorded@ == operation@ && reserved == generation); // checks revive_reservation_result with revive_terminal_cases::check_revive_reservation in revive_rollback_reservation_and_roster_require_exact_admission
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
    assert(active is Active); // checks revive_roster_result with revive_terminal_cases::check_revive_roster in revive_rollback_reservation_and_roster_require_exact_admission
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


pub fn check_revive_published_wake(status: AgentStatus) {
    let outcome = revive_published_wake(status);
    assert(outcome is Runnable <==> status is Starting || status is Ready); // checks revive_published_wake_result with revive_terminal_cases::check_revive_published_wake in revive_command_settlement_respects_agent_status_and_exact_cancellation
    assert(outcome is AgentUnavailable <==> status is Failed);
    let ready = revive_published_wake(AgentStatus::Ready);
    assert(ready is Runnable);
    let paused = revive_published_wake(AgentStatus::Paused);
    assert(paused is Refused);
}

pub fn check_revive_cancellation_receipt(wake: CancelledWake<'_>, id: &str, revision: u64, order: u64) {
    let accepted = revive_cancellation_receipt_matches(wake, id, revision, order);
    assert(accepted <==> wake.command@ == id@ && wake.revision as int == revision as int + 1 && wake.order < order); // checks revive_cancellation_receipt_result with revive_terminal_cases::check_revive_cancellation_receipt in revive_command_settlement_respects_agent_status_and_exact_cancellation
    let wake = CancelledWake { command: "wake", revision: 3, order: 2 };
    let exact = revive_cancellation_receipt_matches(wake, "wake", 2, 3);
    assert(exact);
    let wrong = revive_cancellation_receipt_matches(wake, "wake", 2, 2);
    assert(!wrong);
}


pub fn check_revive_control_receipt(cutoff: u64) {
    proof { reveal_strlit("stop"); }
    let receipt = ReviveWakeInterruption {
        sandbox: "sandbox", operation: "revive", origin_fence: 4, prior_revision: 11,
        control: "stop", kind: MajorOpKind::StopAgent, fence: 6, cutoff,
    };
    let exact = revive_interruption_matches(receipt, "sandbox", "revive", 4, 12, 12);
    assert(exact <==> cutoff >= 12); // checks revive_interruption_result with revive_terminal_cases::check_revive_control_receipt in revive_interruption_keeps_only_the_exact_control_and_origin
    let different = revive_interruption_matches(receipt, "sandbox", "revive", 5, 12, 12);
    assert(!different);
    let wrong_kind = ReviveWakeInterruption { kind: MajorOpKind::StartAgent, ..receipt };
    let declined = revive_interruption_matches(wrong_kind, "sandbox", "revive", 4, 12, 12);
    assert(!declined);
}

}

}
