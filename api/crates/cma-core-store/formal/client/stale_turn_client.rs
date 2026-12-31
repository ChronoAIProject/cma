use cma_core_store::stale_turns::rules::*;
use vstd::prelude::*;

verus! {

proof fn stale_names_differ()
    ensures
        "invalid_scan_state"@ != "proof_byte_budget"@,
        "database_unavailable"@ != "evidence_unavailable"@,
        "identity_changed"@ != "canonical_result"@,
        "tool_active"@ != "output_gap"@,
        "in_progress"@ != "waiting_action"@,
        "$lte"@ != "$gt"@,
        "turn_started"@ != "agent_message"@,
        "usage_updated"@ != "turn_started"@,
        "usage_updated"@ != "turn_completed"@,
        "usage_updated"@ != "turn_failed"@,
        "usage_updated"@ != "turn_interrupted"@,
        "usage_updated"@ != "conversation_gap"@,
        "usage_updated"@ != "agent_message"@,
        "usage_updated"@ != "tool_output_reported"@,
        "usage_updated"@ != "tool_call_started"@,
        "usage_updated"@ != "tool_call_updated"@,
{
    reveal_strlit("invalid_scan_state"); reveal_strlit("proof_byte_budget");
    reveal_strlit("database_unavailable"); reveal_strlit("evidence_unavailable");
    reveal_strlit("identity_changed"); reveal_strlit("canonical_result");
    reveal_strlit("tool_active"); reveal_strlit("output_gap");
    reveal_strlit("in_progress"); reveal_strlit("waiting_action");
    reveal_strlit("$lte"); reveal_strlit("$gt");
    reveal_strlit("turn_started"); reveal_strlit("agent_message"); reveal_strlit("usage_updated");
    reveal_strlit("turn_completed"); reveal_strlit("turn_failed"); reveal_strlit("turn_interrupted");
    reveal_strlit("conversation_gap"); reveal_strlit("tool_output_reported");
    reveal_strlit("tool_call_started"); reveal_strlit("tool_call_updated");
    assert("invalid_scan_state"@.len() != "proof_byte_budget"@.len());
    assert("database_unavailable"@[0] != "evidence_unavailable"@[0]);
    assert("identity_changed"@[0] != "canonical_result"@[0]);
    assert("tool_active"@[0] != "output_gap"@[0]);
    assert("in_progress"@[0] != "waiting_action"@[0]);
    assert("$lte"@.len() != "$gt"@.len());
    assert("turn_started"@[0] != "agent_message"@[0]);
    assert("usage_updated"@[0] != "turn_started"@[0]);
    assert("usage_updated"@[0] != "turn_completed"@[0]);
    assert("usage_updated"@[0] != "turn_failed"@[0]);
    assert("usage_updated"@[0] != "turn_interrupted"@[0]);
    assert("usage_updated"@[0] != "conversation_gap"@[0]);
    assert("usage_updated"@[0] != "agent_message"@[0]);
    assert("usage_updated"@[0] != "tool_output_reported"@[0]);
    assert("usage_updated"@[0] != "tool_call_started"@[0]);
    assert("usage_updated"@[0] != "tool_call_updated"@[0]);
}

/// What MongoDB answers for one comparison of two numbers.
spec fn compared(operator: Seq<char>, left: int, right: int) -> bool {
    if operator == "$gt"@ { left > right } else { operator == "$lte"@ && left <= right }
}

fn failure_names() {
    let invalid = scan_failure_name(ScanFailure::Invalid);
    let budget = scan_failure_name(ScanFailure::ProofBudget);
    let database = scan_failure_name(ScanFailure::Database);
    let evidence = scan_failure_name(ScanFailure::Evidence);
    proof { stale_names_differ(); }
    assert(invalid@ != budget@ && database@ != evidence@ && database@ == "database_unavailable"@); // checks scan_failure_name_rule with stale_turn_client::failure_names in stale_turns::each_failure_keeps_its_public_name
}

fn positive_numbers(value: i64) {
    let zero = positive_number(Some(0));
    let negative = positive_number(Some(-1));
    let one = positive_number(Some(1));
    let any = positive_number(Some(value));
    assert(zero is None && negative is None && one == Some(1u64) && (any is Some ==> value > 0)); // checks positive_number_rule with stale_turn_client::positive_numbers in stale_turns::only_a_number_above_zero_is_read
}

fn hold_names() {
    let identity = progress_hold_name(ProgressHold::IdentityChanged);
    let settled = progress_hold_name(ProgressHold::CanonicalResult);
    let tool = progress_hold_name(ProgressHold::ToolActive);
    let gap = progress_hold_name(ProgressHold::OutputGap);
    proof { stale_names_differ(); }
    assert(identity@ != settled@ && tool@ != gap@ && settled@ == "canonical_result"@); // checks progress_hold_name_rule with stale_turn_client::hold_names in stale_turns::a_turn_is_quiet_only_after_its_whole_history
}

fn progress_rows(turn: u64, seq: u64, at: u64)
    requires 0 < turn < u64::MAX - 1, seq != turn,
{
    let start = ProgressState { turn, next: turn, latest_at: 0, hold: None };
    let row = ProgressRow { seq: Some(turn), kind: Some("turn_started"), at: Some(at), turn: Some(turn), origin: Some("command:a"), call: None, status: None };
    let first = progress_step(start, "command:a", row);
    let skipped = progress_step(start, "command:a", ProgressRow { seq: Some(seq), ..row });
    let foreign = progress_step(start, "command:a", ProgressRow { turn: Some(seq), ..row });
    let other = ProgressState { turn, next: turn + 1, latest_at: 5, hold: None };
    let usage = progress_step(other, "command:a", ProgressRow { seq: Some(turn + 1), kind: Some("usage_updated"), at: Some(9), ..row });
    proof { stale_names_differ(); }
    assert(first is Some && first->Some_0.0.hold is None && first->Some_0.0.next == turn + 1 && skipped is None && foreign->Some_0.0.hold == Some(ProgressHold::IdentityChanged) && usage->Some_0.0.latest_at == 5); // checks progress_step_rule with stale_turn_client::progress_rows in stale_turns::a_row_moves_the_turn_only_in_order_and_for_its_command
}

fn progress_quiet_time(turn: u64, hold: ProgressHold)
    requires 0 < turn < u64::MAX,
{
    let read = ProgressState { turn, next: turn + 1, latest_at: 10, hold: None };
    let quiet = progress_quiet(read, turn, 0, 25);
    let unread = progress_quiet(read, turn + 1, 0, 25);
    let running = progress_quiet(read, turn, 1, 25);
    let early = progress_quiet(read, turn, 0, 9);
    let held = progress_quiet(ProgressState { hold: Some(hold), ..read }, turn, 0, 25);
    assert(quiet == Ok::<u64, ProgressHold>(15) && unread is Err && running == Err::<u64, ProgressHold>(ProgressHold::ToolActive) && early is Err && held == Err::<u64, ProgressHold>(hold)); // checks progress_quiet_rule with stale_turn_client::progress_quiet_time in stale_turns::a_turn_is_quiet_only_after_its_whole_history
}

fn budget_charges(remaining: i64, bytes: i64) {
    let exact = budget_charge(7, 7);
    let over = budget_charge(7, 8);
    let empty = budget_charge(7, 0);
    let any = budget_charge(remaining, bytes);
    assert(exact == (BudgetCharge::Covered { left: 0 }) && over == (BudgetCharge::Exhausted { left: 0 }) && empty is Invalid && (any matches BudgetCharge::Covered { left } ==> 0 <= left < remaining)); // checks budget_charge_rule with stale_turn_client::budget_charges in stale_turns::a_charge_never_spends_more_than_the_budget
}

fn budget_transfer(remaining: i64, row_cap: i64) {
    let cap = budget_transfer_cap(remaining, row_cap);
    let small = budget_transfer_cap(3, 9);
    let limited = budget_transfer_cap(9, 3);
    assert(cap <= remaining && cap <= row_cap && small == 3 && limited == 3); // checks budget_transfer_cap_rule with stale_turn_client::budget_transfer in stale_turns::an_oversized_row_empties_the_budget
}

fn budget_rows(evidence: u64) {
    let kept = budget_row(Some(evidence));
    let missing = budget_row::<u64>(None);
    assert(kept == BudgetRow::Evidence(evidence) && missing == (BudgetRow::<u64>::Oversized { left: 0 })); // checks budget_row_rule with stale_turn_client::budget_rows in stale_turns::an_oversized_row_empties_the_budget
}

fn lane_statuses() {
    let first = lane_status(Lane::InProgress);
    let second = lane_status(Lane::WaitingAction);
    proof { stale_names_differ(); }
    assert(first@ == "in_progress"@ && second@ != first@); // checks lane_status_rule with stale_turn_client::lane_statuses in stale_turns::a_stored_lane_is_read_only_from_its_exact_name
}

fn stored_lanes(name: &str) {
    let first = stored_lane("in_progress");
    let second = stored_lane("waiting_action");
    let any = stored_lane(name);
    proof { stale_names_differ(); }
    assert(first == Some(Lane::InProgress) && second == Some(Lane::WaitingAction) && (any is Some ==> name@ == "in_progress"@ || name@ == "waiting_action"@)); // checks stored_lane_rule with stale_turn_client::stored_lanes in stale_turns::a_stored_lane_is_read_only_from_its_exact_name
}

fn lanes_alternate(lane: Lane) {
    let other = other_lane(lane);
    let again = other_lane(other);
    assert(other != lane && again == lane); // checks other_lane_rule with stale_turn_client::lanes_alternate in stale_turns::a_traversal_ends_only_after_both_lanes
}

fn scan_leases(Ghost(expiry): Ghost<int>, Ghost(clock): Ghost<int>) {
    let lease = scan_lease();
    proof { stale_names_differ(); }
    assert(compared(lease.take@, expiry, clock) != compared(lease.keep@, expiry, clock) && 10_000 < lease.milliseconds < 30_000); // checks scan_lease_rule with stale_turn_client::scan_leases in stale_turns::a_scan_lease_has_one_holder_at_every_moment
}

fn scan_claims(schema: Option<i64>, stored: Option<&str>) {
    let ours = scan_claim(Some(1), 1, Some("token"), "token");
    let foreign = scan_claim(Some(2), 1, Some("token"), "token");
    let absent = scan_claim(Some(1), 1, None, "token");
    let any = scan_claim(schema, 1, stored, "token");
    assert(ours is Held && foreign is Invalid && absent is Other && (any is Held ==> schema == Some(1i64) && stored is Some && stored->Some_0@ == "token"@)); // checks scan_claim_rule with stale_turn_client::scan_claims in stale_turns::a_claim_needs_our_schema_and_our_token
}

fn scan_moves(after: &str) {
    let first = scan_move(Lane::InProgress, true, Some("b"), Some("a"));
    let second = scan_move(Lane::WaitingAction, true, Some("b"), Some("a"));
    let same = scan_move(Lane::WaitingAction, false, None, Some(after));
    assert(!first.wrapped && first.lane is WaitingAction && second.wrapped && second.lane is InProgress && second.after is None && same.lane is WaitingAction && same.after is Some && same.after->Some_0@ == after@ && !same.wrapped); // checks scan_move_rule with stale_turn_client::scan_moves in stale_turns::the_scan_continues_after_the_last_examined_row
}

fn lane_pages(after: &str) {
    let start = lane_page(Lane::InProgress, None);
    let next = lane_page(Lane::WaitingAction, Some(after));
    assert(start.after is None && start.limit == -128 && next.status@ == "waiting_action"@ && next.after is Some && next.after->Some_0.0@ == "$gt"@ && next.after->Some_0.1@ == after@); // checks lane_page_rule with stale_turn_client::lane_pages in stale_turns::the_scan_continues_after_the_last_examined_row
}

fn last_pages() {
    let full = last_page(128);
    let short = last_page(127);
    assert(!full && short); // checks last_page_rule with stale_turn_client::last_pages in stale_turns::the_scan_continues_after_the_last_examined_row
}

fn owned_continues(agent: &str, order: i64, Ghost(row): Ghost<(int, int)>, Ghost(at): Ghost<spec_fn(Seq<char>) -> int>) {
    let after = owned_after(agent, order);
    proof { stale_names_differ(); }
    let ghost read = compared(after.later_agent.0@, row.0, at(after.later_agent.1@)) || (row.0 == at(after.same_agent@) && compared(after.later_order.0@, row.1, after.later_order.1 as int));
    assert(read == (row.0 > at(agent@) || (row.0 == at(agent@) && row.1 > order))); // checks owned_after_rule with stale_turn_client::owned_continues in stale_turns::an_owned_lane_continues_after_the_last_examined_row
}

fn owned_steps(examined: usize, rows: usize) {
    let done = owned_step(true, 3, 3);
    let partial = owned_step(true, 2, 3);
    let none = owned_step(false, 0, 3);
    let any = owned_step(false, examined, rows);
    assert(done is Restart && partial == (OwnedStep::After { row: 1 }) && none is Stay && !(any is Restart) && (any matches OwnedStep::After { row } ==> row < rows)); // checks owned_step_rule with stale_turn_client::owned_steps in stale_turns::an_owned_lane_continues_after_the_last_examined_row
}

fn owned_traversal() {
    let first = owned_wraps(false, false, Lane::InProgress, OwnedStep::Restart);
    let again = owned_wraps(first.in_progress, first.waiting_action, Lane::InProgress, OwnedStep::Restart);
    let both = owned_wraps(first.in_progress, first.waiting_action, Lane::WaitingAction, OwnedStep::Restart);
    assert(!first.complete && first.in_progress && !again.complete && both.complete && !both.in_progress && !both.waiting_action); // checks owned_wraps_rule with stale_turn_client::owned_traversal in stale_turns::a_traversal_ends_only_after_both_lanes
}

fn owned_pages(agents: usize, agent: &str, order: i64) {
    let nothing = owned_page(0, Lane::InProgress, Some((agent, order)));
    let first = owned_page(2, Lane::WaitingAction, None);
    let next = owned_page(2, Lane::InProgress, Some((agent, order)));
    let any = owned_page(agents, Lane::InProgress, None);
    assert(nothing is None && (any is None <==> agents == 0) && first is Some && first->Some_0.after is None && first->Some_0.status@ == "waiting_action"@ && next is Some && next->Some_0.limit == -128 && next->Some_0.after is Some && next->Some_0.after->Some_0.same_agent@ == agent@ && next->Some_0.after->Some_0.later_order.1 == order); // checks owned_page_rule with stale_turn_client::owned_pages in stale_turns::an_owned_page_without_an_agent_reads_nothing
}

fn transfer_plans(remaining: i64) {
    let plan = transfer_plan(remaining, 9);
    assert(plan.within@ == "$lte"@ && plan.size@ == "$bsonSize"@ && plan.row@ == "$$ROOT"@ && plan.oversized@ == "$$REMOVE"@ && plan.cap <= remaining && plan.cap <= 9 && (plan.cap == remaining || plan.cap == 9)); // checks transfer_plan_rule with stale_turn_client::transfer_plans in stale_turns::an_oversized_row_empties_the_budget
}

fn point_reads(snapshot: bool, remaining: i64) {
    let plain = point_read(snapshot, None, 9);
    let budgeted = point_read(snapshot, Some(remaining), 9);
    assert(plain.snapshot == snapshot && plain.transfer is None && budgeted.snapshot == snapshot && budgeted.transfer is Some && budgeted.transfer->Some_0.cap <= remaining && budgeted.transfer->Some_0.cap <= 9); // checks point_read_rule with stale_turn_client::point_reads in stale_turns::a_point_read_is_limited_and_charged_only_inside_a_budget
}

fn point_rows(budget: u8, row: u64) {
    let missing = point_row::<u8, u64>(Some(budget), None);
    let plain = point_row::<u8, u64>(None, Some(row));
    let charged = point_row(Some(budget), Some(row));
    assert(missing is Missing && plain == PointRow::<u8, u64>::Plain(row) && charged == PointRow::Charged(budget, row)); // checks point_row_rule with stale_turn_client::point_rows in stale_turns::a_point_read_is_limited_and_charged_only_inside_a_budget
}

/// What MongoDB returns for one stored value behind the gate.
spec fn returned(gate: TextGate, is_text: bool, bytes: int) -> bool {
    gate.same@ == "$eq"@ && gate.type_of@ == "$type"@ && gate.text@ == "string"@ && is_text
        && gate.size@ == "$strLenBytes"@ && compared(gate.within@, bytes, gate.max_bytes as int)
}

fn progress_texts(Ghost(is_text): Ghost<bool>, Ghost(bytes): Ghost<int>) {
    let kind = progress_text(ProgressText::Kind);
    let call = progress_text(ProgressText::Call);
    proof { stale_names_differ(); }
    assert(kind.path@ == "$record.kind.type"@ && returned(kind, is_text, bytes) == (is_text && bytes <= 64) && call.path@ == "$record.kind.call_id"@ && returned(call, is_text, bytes) == (is_text && bytes <= 256)); // checks progress_text_rule with stale_turn_client::progress_texts in stale_turns::a_progress_row_returns_only_bounded_texts
}

fn progress_starts(turn: u64) {
    let start = progress_start(turn);
    assert(start.turn == turn && start.next == turn && start.latest_at == 0 && start.hold is None); // checks progress_start_rule with stale_turn_client::progress_starts in stale_turns::a_row_moves_the_turn_only_in_order_and_for_its_command
}

}
