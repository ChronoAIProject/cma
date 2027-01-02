use cma_core_store::cancel_output_revisions::rules::*;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

// One stored value, reduced to a number.
struct Stored { value: u64 }

fn same_stored(left: &Stored, right: &Stored) -> (same: bool)
    ensures same == (*left == *right),
{
    left.value == right.value
}

fn a_proof_counts_for_one_exact_agent() {
    let stored = ProofIdentity { created_at: Some("a"), generation: Some(2), through: Some(9) };
    let current = proof_is_current(stored, "a", Some(2), 9);
    let recreated = proof_is_current(stored, "b", Some(2), 9);
    let restarted = proof_is_current(stored, "a", Some(3), 9);
    let unbound = proof_is_current(ProofIdentity { generation: None, ..stored }, "a", None, 9);
    let written = proof_is_current(stored, "a", Some(2), 10);
    proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@.len() == 1 && "a"@[0] != "b"@[0]); }
    assert(current && !recreated && !restarted && !unbound && !written); // checks output_proof_current_rule with cancel_output_revisions_client::a_proof_counts_for_one_exact_agent in cancel_output_revisions::a_proof_counts_for_one_exact_agent
}

fn text_bridges_only_earlier_revisions() {
    let stored = StoredRange { from: Some(5), turn: Some(7) };
    let bridged = text_floor(Some(7), 7, stored, 9);
    let own = text_floor(Some(7), 7, stored, 5);
    let zero = text_floor(Some(7), 7, StoredRange { from: Some(0), ..stored }, 9);
    let other = text_floor(Some(8), 8, stored, 9);
    let idle = text_floor(None, 7, stored, 9);
    assert(bridged == Some(5u64) && own is None && zero is None && other is None && idle is None); // checks output_text_floor_rule with cancel_output_revisions_client::text_bridges_only_earlier_revisions in cancel_output_revisions::ranges_belong_to_the_active_turn
}

fn progress_needs_the_same_admission_fence() {
    let stored = StoredRange { from: Some(5), turn: Some(7) };
    let own = progress_floor(Some(7), 7, stored, 5, Some(3), Some(3));
    let later = progress_floor(Some(7), 7, stored, 4, Some(3), Some(3));
    let refused = progress_floor(Some(7), 7, stored, 9, Some(3), Some(4));
    let unfenced = progress_floor(Some(7), 7, stored, 9, None, None);
    let other = progress_floor(Some(8), 8, stored, 9, Some(3), Some(3));
    assert(own == Some(5u64) && later is None && refused is None && unfenced is None && other is None); // checks output_progress_floor_rule with cancel_output_revisions_client::progress_needs_the_same_admission_fence in cancel_output_revisions::ranges_belong_to_the_active_turn
}

fn a_batch_moves_both_counters() {
    let two = consecutive_batch(2, 4, 5, 10, 12);
    let empty = consecutive_batch(0, 4, 5, 10, 10);
    let revision = consecutive_batch(2, 4, 6, 10, 12);
    let sequence = consecutive_batch(2, 4, 5, 10, 13);
    let last = consecutive_batch(1, u64::MAX, 0, 10, 11);
    assert(two && !empty && !revision && !sequence && !last); // checks output_batch_rule with cancel_output_revisions_client::a_batch_moves_both_counters in cancel_output_revisions::a_batch_moves_both_counters
}

fn output_confirms_only_its_own_message() {
    let sent = RetainedOperation { sequence: 6, turn: 7, generation: 2, message: true, stage: DeliveryStage::DispatchFenced };
    let fenced = confirms_execution(sent, 6, Some(7), Some(2));
    let written = confirms_execution(RetainedOperation { stage: DeliveryStage::WriteConfirmed, ..sent }, 6, Some(7), Some(2));
    let done = confirms_execution(RetainedOperation { stage: DeliveryStage::Other, ..sent }, 6, Some(7), Some(2));
    let control = confirms_execution(RetainedOperation { message: false, ..sent }, 6, Some(7), Some(2));
    let other = confirms_execution(sent, 5, Some(7), Some(2));
    let turn = confirms_execution(sent, 6, Some(8), Some(2));
    let restarted = confirms_execution(sent, 6, Some(7), Some(3));
    assert(fenced && written && !done && !control && !other && !turn && !restarted); // checks output_execution_rule with cancel_output_revisions_client::output_confirms_only_its_own_message in cancel_output_revisions::output_confirms_only_its_own_message
}

fn a_stored_count_is_not_negative() {
    let zero = stored_count(Some(0));
    let most = stored_count(Some(i64::MAX));
    let negative = stored_count(Some(-1));
    let absent = stored_count(None);
    assert(zero == Some(0u64) && most == Some(i64::MAX as u64) && negative is None && absent is None); // checks output_stored_count_rule with cancel_output_revisions_client::a_stored_count_is_not_negative in cancel_output_revisions::stored_numbers_keep_their_value
}

fn output_leaves_the_rest_of_the_agent_alone() {
    let agent = Stored { value: 1 };
    let changed = Stored { value: 2 };
    let kept = output_only(&RebuiltAgent { rebuilt: &agent, published: &agent }, None::<UsageReport<Stored>>, same_stored, same_stored);
    let moved = output_only(&RebuiltAgent { rebuilt: &agent, published: &changed }, None::<UsageReport<Stored>>, same_stored, same_stored);
    let exact = output_only(&RebuiltAgent { rebuilt: &agent, published: &agent },
        Some(UsageReport { derived: Some(&changed), reported: &changed }), same_stored, same_stored);
    let other = output_only(&RebuiltAgent { rebuilt: &agent, published: &agent },
        Some(UsageReport { derived: Some(&agent), reported: &changed }), same_stored, same_stored);
    let unexplained = output_only(&RebuiltAgent { rebuilt: &agent, published: &agent },
        Some(UsageReport { derived: None, reported: &changed }), same_stored, same_stored);
    assert(kept && !moved && exact && !other && !unexplained); // checks output_only_rule with cancel_output_revisions_client::output_leaves_the_rest_of_the_agent_alone in cancel_output_revisions::output_leaves_the_rest_of_the_agent_alone
}

fn usage_only_grows() {
    let old = Stored { value: 1 };
    let new = Stored { value: 2 };
    let turn = TurnTokens { sequence: 7, input: 5, output: 5 };
    let counters = UsageCounters { input: 10, output: 10, turn: Some(turn) };
    let usage = PriorUsage { counters, stored: &new };
    let first = usage_advances(&usage, "a", None, Some(7), Some("a"), same_stored);
    let grown = usage_advances(&usage, "a", Some(PriorUsage { counters, stored: &old }), Some(7), Some("a"), same_stored);
    let repeated = usage_advances(&usage, "a", Some(PriorUsage { counters, stored: &new }), Some(7), Some("a"), same_stored);
    let fallen = usage_advances(&usage, "a", Some(PriorUsage { counters: UsageCounters { input: 11, ..counters }, stored: &old }), Some(7), Some("a"), same_stored);
    let turn_falls = usage_advances(&usage, "a", Some(PriorUsage {
        counters: UsageCounters { turn: Some(TurnTokens { output: 6, ..turn }), ..counters }, stored: &old }), Some(7), Some("a"), same_stored);
    let next_turn = usage_advances(&usage, "a", Some(PriorUsage {
        counters: UsageCounters { turn: Some(TurnTokens { sequence: 6, output: 6, ..turn }), ..counters }, stored: &old }), Some(7), Some("a"), same_stored);
    let other_turn = usage_advances(&usage, "a", None, Some(8), Some("a"), same_stored);
    let unopened = usage_advances(&usage, "a", None, Some(7), None, same_stored);
    assert(first && grown && !repeated && !fallen && !turn_falls && next_turn && !other_turn && !unopened); // checks output_usage_rule with cancel_output_revisions_client::usage_only_grows in cancel_output_revisions::usage_only_grows
}

fn a_mode_belongs_to_one_runtime() {
    let settings = Stored { value: 1 };
    let changed = Stored { value: 2 };
    let before = ModeScope { generation: Some(2), conversation: Some("a"), settings: &settings };
    let kept = prior_mode(Some("m"), &before, &before, same_stored);
    let restarted = prior_mode(Some("m"), &before, &ModeScope { generation: Some(3), ..before }, same_stored);
    let closed = prior_mode(Some("m"), &before, &ModeScope { conversation: None, ..before }, same_stored);
    let configured = prior_mode(Some("m"), &before, &ModeScope { settings: &changed, ..before }, same_stored);
    let unbound = ModeScope { generation: None, ..before };
    let never = prior_mode(Some("m"), &unbound, &unbound, same_stored);
    assert(output_text(kept) == Some("m"@) && restarted is None && closed is None && configured is None && never is None); // checks output_prior_mode_rule with cancel_output_revisions_client::a_mode_belongs_to_one_runtime in cancel_output_revisions::a_mode_belongs_to_one_runtime
}

fn every_event_has_one_effect() {
    let text = presented_event(OutputEvent::AgentMessageDelta(1));
    let nothing = presented_event(OutputEvent::AgentMessageDelta(0));
    let tool = presented_event(OutputEvent::ToolOutputReported);
    let message = presented_event(OutputEvent::AgentMessage);
    let usage = presented_event(OutputEvent::UsageUpdated);
    let turn = presented_event(OutputEvent::OwnerMessage);
    let unlisted = presented_event(OutputEvent::Unlisted);
    let mode = presented_event(OutputEvent::ModeChanged("m"));
    assert(text == (PresentedEvent::Text { empty: false }) && nothing == (PresentedEvent::Text { empty: true }) && tool is Tool && message is Message && usage is Usage && turn is Boundary && unlisted is Other && (mode matches PresentedEvent::Mode(digest) && digest@ == "m"@)); // checks output_event_rule with cancel_output_revisions_client::every_event_has_one_effect in cancel_output_revisions::every_event_has_one_effect
}

fn a_flushed_message_precedes_other_output() {
    let tool = flushed_message(&[PresentedEvent::Message, PresentedEvent::Tool]);
    let alone = flushed_message(&[PresentedEvent::Message]);
    let events: &[PresentedEvent] = &[PresentedEvent::Message, PresentedEvent::Tool, PresentedEvent::Text { empty: false }];
    let text = flushed_message(events);
    let later = flushed_message(&[PresentedEvent::Tool, PresentedEvent::Message]);
    assert(events@[2] is Text);
    assert(tool && !alone && !text && !later); // checks output_flushed_message_rule with cancel_output_revisions_client::a_flushed_message_precedes_other_output in cancel_output_revisions::progress_continues_or_ends_a_range
}

fn progress_continues_or_ends_a_range() {
    let known = [PresentedEvent::Tool, PresentedEvent::Mode("m")];
    let boundary = [PresentedEvent::Tool, PresentedEvent::Boundary];
    let kept = presented_run(Some("m"), true, &known);
    let first = presented_run(None, true, &known);
    let changed = presented_run(Some("m"), false, &known);
    let ended = presented_run(Some("m"), true, &boundary);
    proof {
        reveal_with_fuel(output_run_after, 4);
        assert(!output_flushed_message_rule(known@, true) && !output_flushed_message_rule(boundary@, true));
    }
    assert(kept.extends && output_text(kept.mode) == Some("m"@) && !first.extends && output_text(first.mode) == Some("m"@) && !changed.extends && !ended.extends && output_text(ended.mode) == Some("m"@)); // checks output_presented_run_rule with cancel_output_revisions_client::progress_continues_or_ends_a_range in cancel_output_revisions::progress_continues_or_ends_a_range
}

fn a_range_keeps_its_start_only_when_continued() {
    let known = PresentedRun { extends: true, mode: Some("m") };
    let ended = PresentedRun { extends: false, mode: None };
    let kept = presented_anchor(known, Some(7), Some(5), 9, Some(2), Some(3));
    let fresh = presented_anchor(ended, Some(7), Some(5), 9, Some(2), Some(3));
    let idle = presented_anchor(known, None, Some(5), 9, Some(2), Some(3));
    let nothing = presented_anchor(ended, None, None, 9, Some(2), Some(3));
    let unfenced = presented_anchor(known, Some(7), Some(5), 9, Some(2), None);
    assert(kept == Some(PresentedAnchor { from: 5, generation: 2, fence: 3 }) && fresh == Some(PresentedAnchor { from: 9, generation: 2, fence: 3 }) && idle == Some(PresentedAnchor { from: 9, generation: 2, fence: 3 }) && nothing is None && unfenced is None); // checks output_presented_anchor_rule with cancel_output_revisions_client::a_range_keeps_its_start_only_when_continued in cancel_output_revisions::a_range_keeps_its_start_only_when_continued
}

fn only_text_grows_the_text_range() {
    let text: &[PresentedEvent] = &[PresentedEvent::Text { empty: false }];
    let mixed: &[PresentedEvent] = &[PresentedEvent::Text { empty: false }, PresentedEvent::Tool];
    let blank: &[PresentedEvent] = &[PresentedEvent::Text { empty: true }];
    let grown = text_only(true, text);
    let changed = text_only(false, text);
    let tool = text_only(true, mixed);
    let nothing = text_only(true, blank);
    assert(mixed@[1] is Tool && blank@[0] == (PresentedEvent::Text { empty: true }));
    assert(grown && !changed && !tool && !nothing); // checks output_text_only_rule with cancel_output_revisions_client::only_text_grows_the_text_range in cancel_output_revisions::only_text_grows_the_text_range
}

fn a_number_is_stored_exactly_or_refused() {
    let most = stored_number(i64::MAX as u64);
    let above = stored_number(i64::MAX as u64 + 1);
    assert(most == Some(i64::MAX) && above is None); // checks output_stored_number_rule with cancel_output_revisions_client::a_number_is_stored_exactly_or_refused in cancel_output_revisions::stored_numbers_keep_their_value
}

fn a_text_range_ends_at_this_revision() {
    let first = text_range(None, 4, 5, Some(7), Some(2));
    let grown = text_range(Some(1), 4, 5, Some(7), Some(2));
    let idle = text_range(None, 4, 5, None, Some(2));
    let unbound = text_range(None, 4, 5, Some(7), None);
    let large = text_range(None, 4, 5, Some(u64::MAX), Some(2));
    assert(first == Some(TextRange { from: 4, through: 5, turn: 7, generation: 2 }) && grown == Some(TextRange { from: 1, through: 5, turn: 7, generation: 2 }) && idle is None && unbound is None && large is None); // checks output_text_range_rule with cancel_output_revisions_client::a_text_range_ends_at_this_revision in cancel_output_revisions::a_text_range_ends_at_this_revision
}

fn a_withdrawal_moves_the_fence() {
    let state = WithdrawalState { replay: false, floor: Some(5), turn: Some(7), revision: 9, fence: Some(3), generation: Some(2) };
    let first = withdrawal(state);
    let again = withdrawal(WithdrawalState { replay: true, ..state });
    let unseen = withdrawal(WithdrawalState { replay: true, floor: None, ..state });
    let idle = withdrawal(WithdrawalState { turn: None, ..state });
    let unfenced = withdrawal(WithdrawalState { fence: None, ..state });
    let full = withdrawal(WithdrawalState { revision: i64::MAX as u64, ..state });
    assert(first == Withdrawal::Restart(WithdrawalAnchor { revision: 10, fence: 4, turn: 7, generation: 2 }) && again is FenceAndPresentation && unseen is Fence && idle is Fence && unfenced is Refused && full is Refused); // checks output_withdrawal_rule with cancel_output_revisions_client::a_withdrawal_moves_the_fence in cancel_output_revisions::a_withdrawal_moves_the_fence
}

fn an_interrupt_follows_proved_progress() {
    let request = ClaimedInterrupt {
        claimed: true, guarded: true, expected_revision: 5, expected_last_seq: 10, revision: 6, last_seq: 11,
        reported: Some(11), interrupts: true, sequence: 11,
    };
    let current = CurrentProgress { status: AgentStatus::Working, revision: 8, last_seq: 13, text_floor: None, progress_floor: Some(5) };
    let moved = interrupt_position(request, current);
    let unproved = interrupt_position(request, CurrentProgress { progress_floor: Some(6), ..current });
    let ready = interrupt_position(request, CurrentProgress { status: AgentStatus::Ready, ..current });
    let unclaimed = interrupt_position(ClaimedInterrupt { claimed: false, ..request }, current);
    let same = interrupt_position(request, CurrentProgress { revision: 5, ..current });
    let full = interrupt_position(request, CurrentProgress { revision: u64::MAX, ..current });
    assert(moved == Some(InterruptPosition { sequence: 14, revision: 9 }) && unproved is None && ready is None && unclaimed is None && same is None && full is None); // checks output_interrupt_rule with cancel_output_revisions_client::an_interrupt_follows_proved_progress in cancel_output_revisions::an_interrupt_follows_proved_progress
}

fn an_interrupt_takes_only_presented_usage() {
    let presented = takes_usage(true, Some(5), 5);
    let later = takes_usage(true, Some(6), 5);
    let unchanged = takes_usage(false, Some(5), 5);
    let unseen = takes_usage(true, None, 5);
    assert(presented && !later && !unchanged && !unseen); // checks output_interrupt_usage_rule with cancel_output_revisions_client::an_interrupt_takes_only_presented_usage in cancel_output_revisions::an_interrupt_takes_only_presented_usage
}

fn an_interrupt_changes_nothing_else() {
    let agent = Stored { value: 1 };
    let changed = Stored { value: 2 };
    let alone = interrupt_alone(&RebuiltAgent { rebuilt: &agent, published: &agent }, same_stored);
    let other = interrupt_alone(&RebuiltAgent { rebuilt: &agent, published: &changed }, same_stored);
    assert(alone && !other); // checks output_interrupt_alone_rule with cancel_output_revisions_client::an_interrupt_changes_nothing_else in cancel_output_revisions::an_interrupt_changes_nothing_else
}

/// The same inputs have one answer.
proof fn output_only_has_one_answer<'a, A, E, F: Copy + Fn(&'a A, &'a A) -> bool, G: Copy + Fn(&'a E, &'a E) -> bool>(
    agent: &RebuiltAgent<'a, A>, usage: Option<UsageReport<'a, E>>, same_agent: F, same_event: G, one: bool, other: bool,
)
    requires
        forall |left: &'a A, right: &'a A| same_agent.requires((left, right)),
        forall |left: &'a E, right: &'a E| same_event.requires((left, right)),
        forall |left: &'a A, right: &'a A, yes: bool| !(#[trigger] same_agent.ensures((left, right), yes) && same_agent.ensures((left, right), !yes)),
        forall |left: &'a E, right: &'a E, yes: bool| !(#[trigger] same_event.ensures((left, right), yes) && same_event.ensures((left, right), !yes)),
        output_only_rule(agent, usage, same_agent, same_event, one),
        output_only_rule(agent, usage, same_agent, same_event, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn usage_advances_has_one_answer<'a, T, F: Copy + Fn(&'a T, &'a T) -> bool>(
    usage: &PriorUsage<'a, T>, usage_conversation: &str, previous: Option<PriorUsage<'a, T>>, active_turn: Option<u64>, conversation: Option<&str>, equal: F, one: bool, other: bool,
)
    requires
        forall |left: &'a T, right: &'a T| equal.requires((left, right)),
        forall |left: &'a T, right: &'a T, yes: bool| !(#[trigger] equal.ensures((left, right), yes) && equal.ensures((left, right), !yes)),
        output_usage_rule(usage, usage_conversation, previous, active_turn, conversation, equal, one),
        output_usage_rule(usage, usage_conversation, previous, active_turn, conversation, equal, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn prior_mode_has_one_answer<'a, T, F: Copy + Fn(&'a T, &'a T) -> bool>(
    stored: Option<&'a str>, before: &ModeScope<'a, T>, after: &ModeScope<'a, T>, equal: F, one: Option<&'a str>, other: Option<&'a str>,
)
    requires
        forall |left: &'a T, right: &'a T| equal.requires((left, right)),
        forall |left: &'a T, right: &'a T, yes: bool| !(#[trigger] equal.ensures((left, right), yes) && equal.ensures((left, right), !yes)),
        output_prior_mode_rule(stored, before, after, equal, one),
        output_prior_mode_rule(stored, before, after, equal, other),
    ensures
        (one is Some) == (other is Some) && (one matches Some(left) ==> other matches Some(right) ==> left@ == right@),
{
}

/// The same inputs have one answer.
proof fn interrupt_alone_has_one_answer<'a, T, F: Copy + Fn(&'a T, &'a T) -> bool>(
    agent: &RebuiltAgent<'a, T>, equal: F, one: bool, other: bool,
)
    requires
        forall |left: &'a T, right: &'a T| equal.requires((left, right)),
        forall |left: &'a T, right: &'a T, yes: bool| !(#[trigger] equal.ensures((left, right), yes) && equal.ensures((left, right), !yes)),
        output_interrupt_alone_rule(agent, equal, one),
        output_interrupt_alone_rule(agent, equal, other),
    ensures
        one == other,
{
}

}
