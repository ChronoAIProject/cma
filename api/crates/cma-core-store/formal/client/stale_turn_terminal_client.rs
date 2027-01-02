use cma_core_store::stale_turns::{rules::CheckEnd, terminal_rules::*};
use vstd::prelude::*;

verus! {

pub fn only_deadlines_cut_short() {
    let settled = check_end(Ok(CheckEnd::Settled));
    let progressing = check_end(Ok(CheckEnd::Open));
    let observation = check_end(Err("observation_timeout"));
    let terminal = check_end(Err("terminal_investigation_timeout"));
    let refusal = check_end(Err("output_uncommitted"));
    assert(settled == CheckAction::Clear(CheckEnd::Settled) && progressing == CheckAction::Clear(CheckEnd::Open) && (observation matches CheckAction::Report { reason, end } && reason@ == "observation_timeout"@ && end == CheckEnd::OutOfTime) && (terminal matches CheckAction::Report { reason, end } && reason@ == "terminal_investigation_timeout"@ && end == CheckEnd::OutOfTime) && (refusal matches CheckAction::Report { reason, end } && reason@ == "output_uncommitted"@ && end == CheckEnd::Open)); // checks turn_check_end_rule with stale_turn_terminal_client::only_deadlines_cut_short in stale_turn_terminal::only_deadlines_cut_short
}

pub fn an_early_question_keeps_its_restriction() {
    let observe = investigation_plan(CheckMode::Observe, false);
    let early = investigation_plan(CheckMode::Ask, false);
    let stop = investigation_plan(CheckMode::Stop, false);
    let prewrite = investigation_plan(CheckMode::Stop, true);
    assert(!observe.for_terminal && !observe.prewrite_only && early.for_terminal && early.prewrite_only && stop.for_terminal && !stop.prewrite_only && prewrite.for_terminal && prewrite.prewrite_only); // checks turn_investigation_rule with stale_turn_terminal_client::an_early_question_keeps_its_restriction in stale_turn_terminal::an_early_question_keeps_its_restriction
}

pub fn an_early_hold_keeps_no_check() {
    let selected = select_check(17u64, None);
    let held = select_check(17u64, Some("tool_active"));
    assert(selected.0 == Some(17u64) && selected.1 is None && held.0 is None && (held.1 matches Some(reason) && reason@ == "tool_active"@)); // checks turn_select_check_rule with stale_turn_terminal_client::an_early_hold_keeps_no_check in stale_turn_terminal::an_early_hold_keeps_no_check
}

pub fn refresh_preserves_the_correct_hold() {
    let quiet = observation_action(ObservationUse::Investigate, TurnObservation::Quiet(42u64));
    let open = observation_action::<u64>(ObservationUse::Investigate, TurnObservation::Progressing);
    let held = observation_action::<u64>(ObservationUse::Investigate, TurnObservation::Hold("tool_active"));
    let stop_hold = observation_action::<u64>(ObservationUse::ConfirmStop, TurnObservation::Hold("tool_active"));
    let stop_progressing = observation_action::<u64>(ObservationUse::ConfirmStop, TurnObservation::Progressing);
    let settling = observation_action::<u64>(ObservationUse::ConfirmSettlement, TurnObservation::Progressing);
    let settling_hold = observation_action::<u64>(ObservationUse::ConfirmSettlement, TurnObservation::Hold("tool_active"));
    assert(quiet == ObservationAction::Continue(42u64) && open is Open && (held matches ObservationAction::Hold(reason) && reason@ == "tool_active"@) && (stop_hold matches ObservationAction::Hold(reason) && reason@ == "identity_changed"@) && (stop_progressing matches ObservationAction::Hold(reason) && reason@ == "identity_changed"@) && (settling matches ObservationAction::Hold(reason) && reason@ == "progressing"@) && (settling_hold matches ObservationAction::Hold(reason) && reason@ == "tool_active"@)); // checks turn_observation_action_rule with stale_turn_terminal_client::refresh_preserves_the_correct_hold in stale_turn_terminal::refresh_preserves_the_correct_hold
}

pub fn decline_needs_a_present_empty_assembly() {
    let clock = decline_action(DeclineCheck::Stream { stop_requested: false, has_stream: true });
    let stop = decline_action(DeclineCheck::Stream { stop_requested: true, has_stream: true });
    let no_stream = decline_action(DeclineCheck::Stream { stop_requested: false, has_stream: false });
    let declined = decline_action(DeclineCheck::Assembly { may_ask_now: true, empty: Some(true) });
    let no_checkpoint = decline_action(DeclineCheck::Assembly { may_ask_now: true, empty: None });
    let partial = decline_action(DeclineCheck::Assembly { may_ask_now: true, empty: Some(false) });
    let too_early = decline_action(DeclineCheck::Assembly { may_ask_now: false, empty: Some(true) });
    assert(clock is ReadClock && stop is Skip && no_stream is Skip && declined is Ask && no_checkpoint is Skip && partial is Skip && too_early is Skip); // checks turn_decline_action_rule with stale_turn_terminal_client::decline_needs_a_present_empty_assembly in stale_turn_terminal::decline_needs_a_present_empty_assembly
}

pub fn only_the_permitted_terminal_action_follows() {
    let proof = terminal_action(TerminalAnswer::Decline { prewrite_only: true, answer: Some(Ok(5u64)) });
    let early_unsupported = terminal_action::<u64>(TerminalAnswer::Decline { prewrite_only: true, answer: Some(Err(ProducerRefusal::Unsupported)) });
    let early_unconfirmed = terminal_action::<u64>(TerminalAnswer::Decline { prewrite_only: true, answer: Some(Err(ProducerRefusal::Unconfirmed)) });
    let early_not_asked = terminal_action::<u64>(TerminalAnswer::Decline { prewrite_only: true, answer: None });
    let answered = terminal_action::<u64>(TerminalAnswer::Decline { prewrite_only: false, answer: Some(Err(ProducerRefusal::CanonicalResult)) });
    let read = terminal_action::<u64>(TerminalAnswer::Decline { prewrite_only: false, answer: Some(Err(ProducerRefusal::Unsupported)) });
    let read_unconfirmed = terminal_action::<u64>(TerminalAnswer::Decline { prewrite_only: false, answer: Some(Err(ProducerRefusal::Unconfirmed)) });
    let read_not_asked = terminal_action::<u64>(TerminalAnswer::Decline { prewrite_only: false, answer: None });
    let seal = terminal_action(TerminalAnswer::Seal { answer: Ok(6u64), empty: Some(false) });
    let denied = terminal_action::<u64>(TerminalAnswer::Seal { answer: Err(ProducerRefusal::Unsupported), empty: Some(true) });
    let canonical = terminal_action::<u64>(TerminalAnswer::Seal { answer: Err(ProducerRefusal::CanonicalResult), empty: Some(false) });
    let partial = terminal_action::<u64>(TerminalAnswer::Seal { answer: Err(ProducerRefusal::Unconfirmed), empty: Some(false) });
    let refresh = terminal_action::<u64>(TerminalAnswer::Seal { answer: Err(ProducerRefusal::Unconfirmed), empty: Some(true) });
    let pending = terminal_action::<u64>(TerminalAnswer::Stop(Ok(())));
    let stopped_canonical = terminal_action::<u64>(TerminalAnswer::Stop(Err(ProducerRefusal::CanonicalResult)));
    let refused = terminal_action::<u64>(TerminalAnswer::Stop(Err(ProducerRefusal::Unsupported)));
    let unconfirmed = terminal_action::<u64>(TerminalAnswer::Stop(Err(ProducerRefusal::Unconfirmed)));
    assert(proof == (TerminalAction::UseProof { kind: ProofKind::Unwritten, value: 5u64 }) && (early_unsupported matches TerminalAction::Hold(reason) && reason@ == "producer_seal_unavailable"@) && (early_unconfirmed matches TerminalAction::Hold(reason) && reason@ == "producer_seal_unconfirmed"@) && (early_not_asked matches TerminalAction::Hold(reason) && reason@ == "producer_seal_unconfirmed"@) && (answered matches TerminalAction::Hold(reason) && reason@ == "canonical_result"@) && read is ReadSeal && read_unconfirmed is ReadSeal && read_not_asked is ReadSeal && seal == (TerminalAction::UseProof { kind: ProofKind::Stopped, value: 6u64 }) && (denied matches TerminalAction::Hold(reason) && reason@ == "producer_seal_unavailable"@) && (canonical matches TerminalAction::Hold(reason) && reason@ == "canonical_result"@) && (partial matches TerminalAction::Hold(reason) && reason@ == "output_uncommitted"@) && refresh is RefreshForStop && (pending matches TerminalAction::Hold(reason) && reason@ == "producer_stop_pending"@) && (stopped_canonical matches TerminalAction::Hold(reason) && reason@ == "canonical_result"@) && (refused matches TerminalAction::Hold(reason) && reason@ == "producer_seal_unconfirmed"@) && (unconfirmed matches TerminalAction::Hold(reason) && reason@ == "producer_seal_unconfirmed"@)); // checks turn_terminal_action_rule with stale_turn_terminal_client::only_the_permitted_terminal_action_follows in stale_turn_terminal::only_the_permitted_terminal_action_follows
}

pub fn a_missing_checkpoint_still_allows_a_stop_refresh() {
    let absent = terminal_action::<u64>(TerminalAnswer::Seal { answer: Err(ProducerRefusal::Unconfirmed), empty: None });
    assert(absent is RefreshForStop); // checks turn_terminal_action_rule as turn_terminal_absent_assembly with stale_turn_terminal_client::a_missing_checkpoint_still_allows_a_stop_refresh in stale_turn_terminal::only_the_permitted_terminal_action_follows definition of stale_turns::terminal_rules::terminal_action
}

pub fn proof_counts_both_sizes_and_the_exact_key() {
    let exact = proof_valid(ProofCheck::Identity { kind: ProofKind::Unwritten, matches_unwritten: true, matches_admitted_stop: false, our_stop_key: true });
    let other_key = proof_valid(ProofCheck::Identity { kind: ProofKind::Unwritten, matches_unwritten: true, matches_admitted_stop: false, our_stop_key: false });
    let other_turn = proof_valid(ProofCheck::Identity { kind: ProofKind::Stopped, matches_unwritten: true, matches_admitted_stop: false, our_stop_key: true });
    let stopped = proof_valid(ProofCheck::Identity { kind: ProofKind::Stopped, matches_unwritten: false, matches_admitted_stop: true, our_stop_key: false });
    let wrong_kind = proof_valid(ProofCheck::Identity { kind: ProofKind::Unwritten, matches_unwritten: false, matches_admitted_stop: true, our_stop_key: true });
    assert(exact && !other_key && !other_turn && stopped && !wrong_kind); // checks turn_terminal_proof_rule with stale_turn_terminal_client::proof_counts_both_sizes_and_the_exact_key in stale_turn_terminal::proof_counts_both_sizes_and_the_exact_key
}

pub fn both_size_observations_fit_the_limit() {
    let last = proof_valid(ProofCheck::Size { bytes_read: 4096, encoded_bytes: 4096, limit: 4096 });
    let read = proof_valid(ProofCheck::Size { bytes_read: 4097, encoded_bytes: 4096, limit: 4096 });
    let encoded = proof_valid(ProofCheck::Size { bytes_read: 4096, encoded_bytes: 4097, limit: 4096 });
    assert(last && !read && !encoded); // checks turn_terminal_proof_rule as turn_terminal_size_limit with stale_turn_terminal_client::both_size_observations_fit_the_limit in stale_turn_terminal::proof_counts_both_sizes_and_the_exact_key definition of stale_turns::terminal_rules::proof_valid
}

pub fn a_changed_turn_or_lost_recorder_refuses_the_effect() {
    let same = terminal_fence(TurnFence::Targets { same_turn: true, same_receipt: true });
    let changed = terminal_fence(TurnFence::Targets { same_turn: false, same_receipt: true });
    let receipt = terminal_fence(TurnFence::Targets { same_turn: true, same_receipt: false });
    let key = terminal_fence(TurnFence::StopKey(false));
    let lost = terminal_fence(TurnFence::Recorder(false));
    let recording = terminal_fence(TurnFence::Recorder(true));
    assert(same is Ok && (changed matches Err(reason) && reason@ == "identity_changed"@) && (receipt matches Err(reason) && reason@ == "identity_changed"@) && (key matches Err(reason) && reason@ == "identity_changed"@) && (lost matches Err(reason) && reason@ == "recorder_unavailable"@) && recording is Ok); // checks turn_terminal_fence_rule with stale_turn_terminal_client::a_changed_turn_or_lost_recorder_refuses_the_effect in stale_turn_terminal::a_changed_turn_or_lost_recorder_refuses_the_effect
}

pub fn only_the_fresh_turn_may_settle() {
    let same = terminal_fence(TurnFence::SettlementTarget(true));
    let changed = terminal_fence(TurnFence::SettlementTarget(false));
    assert(same is Ok && (changed matches Err(reason) && reason@ == "identity_changed"@)); // checks turn_terminal_fence_rule as turn_terminal_settlement_target with stale_turn_terminal_client::only_the_fresh_turn_may_settle in stale_turn_terminal::a_changed_turn_or_lost_recorder_refuses_the_effect definition of stale_turns::terminal_rules::terminal_fence
}

pub fn conflict_is_distinct_from_an_unconfirmed_write() {
    let conflict = settlement_hold(true);
    let unconfirmed = settlement_hold(false);
    assert(conflict@ == "terminal_conflict"@ && unconfirmed@ == "terminal_unconfirmed"@); // checks turn_settlement_hold_rule with stale_turn_terminal_client::conflict_is_distinct_from_an_unconfirmed_write in stale_turn_terminal::conflict_is_distinct_from_an_unconfirmed_write
}

} // verus!
