//! Verify when a probe of an open turn holds and when the turn is quiet.
#![feature(proc_macro_hygiene)]

#[path = "../../src/store/stale_turns/evidence/rules.rs"]
mod rules;
use rules::{
    early_hold, hold_name, quiet_turn, unconfirmed_turn, CheckpointEvidence, HoldReason, OpenSend,
    TurnQuiet,
};
use vstd::prelude::*;
verus! {
pub fn check_early_hold(can_ask: bool) {
    proof {
        reveal_strlit("waiting_action");
        reveal_strlit("in_progress");
    }
    let approval = early_hold(Some("waiting_action"), OpenSend::Received, can_ask);
    let confirmed = early_hold(Some("in_progress"), OpenSend::Received, can_ask);
    let fenced = early_hold(Some("in_progress"), OpenSend::Fenced, can_ask);
    let unclear = early_hold(None, OpenSend::Unclear, can_ask);
    let closed = early_hold(None, OpenSend::Closed, can_ask);
    assert(approval == Some(HoldReason::ApprovalPending) && confirmed is None && (fenced is None <==> can_ask) && (unclear is None <==> can_ask) && closed == Some(HoldReason::DeliveryUncertain)); // checks early_hold_rule with check_early_hold in store::stale_turns::evidence::rules_tests::a_probe_holds_for_an_approval_or_an_open_send_without_a_question
}
pub fn check_hold_name() {
    let uncertain = hold_name(HoldReason::DeliveryUncertain);
    let approval = hold_name(HoldReason::ApprovalPending);
    assert(uncertain@ == "delivery_uncertain"@ && approval@ == "approval_pending"@); // checks hold_name_rule with check_hold_name in store::stale_turns::evidence::rules_tests::every_hold_keeps_its_reported_reason
}
pub fn check_unconfirmed_turn(turn: u64) {
    let asked = unconfirmed_turn(true, true, Some(turn));
    let observed = unconfirmed_turn(false, true, Some(turn));
    let received = unconfirmed_turn(true, false, Some(turn));
    let idle = unconfirmed_turn(true, true, None);
    assert(asked == Some(turn) && observed is None && received is None && idle is None); // checks unconfirmed_turn_rule with check_unconfirmed_turn in store::stale_turns::evidence::rules_tests::only_a_terminal_question_looks_past_the_stop_of_an_unreceived_send
}
pub fn check_quiet_turn(for_terminal: bool) {
    let sealed = CheckpointEvidence { assembling: false, sealed: true };
    let idle = quiet_turn(900, false, false, false, None, None);
    let stop = quiet_turn(0, true, false, false, None, None);
    let input = quiet_turn(15, false, for_terminal, true, Some(OpenSend::Fenced), Some(sealed));
    let early = quiet_turn(14, false, for_terminal, true, Some(OpenSend::Fenced), Some(sealed));
    let ended = quiet_turn(0, false, for_terminal, true, Some(OpenSend::Unclear), Some(sealed));
    let open = quiet_turn(899, false, for_terminal, true, Some(OpenSend::Unclear), Some(CheckpointEvidence { assembling: true, sealed: true }));
    let answered = quiet_turn(899, false, for_terminal, false, Some(OpenSend::Unclear), Some(sealed));
    assert(idle == TurnQuiet::Quiet { prewrite_only: false } && stop == idle && (for_terminal ==> input == TurnQuiet::Quiet { prewrite_only: true }) && (!for_terminal ==> input is Progressing) && ended == input && early is Progressing && open is Progressing && answered is Progressing); // checks quiet_turn_rule with check_quiet_turn in store::stale_turns::evidence::rules_tests::a_turn_is_quiet_after_its_wait_or_for_a_stop
}
}
