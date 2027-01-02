use cma_core_store::stale_turns::rules::*;
use std::cmp::Ordering;
use vstd::prelude::*;

verus! {

proof fn stale_names_differ()
    ensures
        "invalid_scan_state"@ != "database_unavailable"@,
        "database_unavailable"@ != "evidence_unavailable"@,
        "identity_changed"@ != "canonical_result"@,
        "tool_active"@ != "output_gap"@,
        "tool_active"@ != "approval_pending"@,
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
        "approval_requested"@ != "approval_resolved"@,
        forall|kind: Seq<char>| #[trigger] progress_approval_kind(kind) ==> kind != "turn_started"@ && !progress_result_kind(kind)
            && kind != "conversation_gap"@ && !progress_output_kind(kind) && !progress_tool_kind(kind),
{
    reveal_strlit("invalid_scan_state"); reveal_strlit("approval_pending");
    reveal_strlit("approval_requested"); reveal_strlit("approval_resolved");
    reveal_strlit("database_unavailable"); reveal_strlit("evidence_unavailable");
    reveal_strlit("identity_changed"); reveal_strlit("canonical_result");
    reveal_strlit("tool_active"); reveal_strlit("output_gap");
    reveal_strlit("in_progress"); reveal_strlit("waiting_action");
    reveal_strlit("$lte"); reveal_strlit("$gt");
    reveal_strlit("turn_started"); reveal_strlit("agent_message"); reveal_strlit("usage_updated");
    reveal_strlit("turn_completed"); reveal_strlit("turn_failed"); reveal_strlit("turn_interrupted");
    reveal_strlit("conversation_gap"); reveal_strlit("tool_output_reported");
    reveal_strlit("tool_call_started"); reveal_strlit("tool_call_updated");
    assert("invalid_scan_state"@[0] != "database_unavailable"@[0]);
    assert("tool_active"@[0] != "approval_pending"@[0]);
    assert("approval_requested"@.len() != "approval_resolved"@.len());
    assert("approval_requested"@[1] == 'p' && "approval_resolved"@[1] == 'p');
    assert("turn_started"@[1] != 'p' && "turn_completed"@[1] != 'p' && "turn_failed"@[1] != 'p' && "turn_interrupted"@[1] != 'p');
    assert("conversation_gap"@[1] != 'p' && "agent_message"@[1] != 'p' && "tool_output_reported"@[1] != 'p');
    assert("tool_call_started"@[1] != 'p' && "tool_call_updated"@[1] != 'p');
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
    let database = scan_failure_name(ScanFailure::Database);
    let evidence = scan_failure_name(ScanFailure::Evidence);
    proof { stale_names_differ(); }
    assert(invalid@ != database@ && database@ != evidence@ && database@ == "database_unavailable"@); // checks scan_failure_name_rule with stale_turn_client::failure_names in stale_turns::each_failure_keeps_its_public_name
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
    let asked = progress_hold_name(ProgressHold::ApprovalPending);
    proof { stale_names_differ(); }
    assert(identity@ != settled@ && tool@ != gap@ && tool@ != asked@ && settled@ == "canonical_result"@); // checks progress_hold_name_rule with stale_turn_client::hold_names in stale_turns::a_turn_is_quiet_only_after_its_whole_history
}

fn progress_rows(turn: u64, seq: u64, at: u64)
    requires 0 < turn < u64::MAX - 1, seq != turn,
{
    let start = ProgressState { turn, next: turn, latest_at: 0, hold: None };
    let row = ProgressRow { seq: Some(turn), kind: Some("turn_started"), at: Some(at), turn: Some(turn), origin: Some("command:a"), call: None, status: None, approval: None };
    let first = progress_step(start, "command:a", row);
    let skipped = progress_step(start, "command:a", ProgressRow { seq: Some(seq), ..row });
    let foreign = progress_step(start, "command:a", ProgressRow { turn: Some(seq), ..row });
    let other = ProgressState { turn, next: turn + 1, latest_at: 5, hold: None };
    let usage = progress_step(other, "command:a", ProgressRow { seq: Some(turn + 1), kind: Some("usage_updated"), at: Some(9), ..row });
    let ended = progress_step(other, "command:a", ProgressRow { seq: Some(turn + 1), kind: Some("turn_failed"), turn: Some(seq), ..row });
    let asked = progress_step(other, "command:a", ProgressRow { seq: Some(turn + 1), kind: Some("approval_requested"), approval: Some("b"), ..row });
    let answered = progress_step(other, "command:a", ProgressRow { seq: Some(turn + 1), kind: Some("approval_resolved"), approval: Some("b"), ..row });
    let unnamed = progress_step(other, "command:a", ProgressRow { seq: Some(turn + 1), kind: Some("approval_requested"), ..row });
    proof { stale_names_differ(); assert(progress_approval_kind("approval_requested"@) && progress_approval_kind("approval_resolved"@)); }
    assert(ended->Some_0.0.hold == Some(ProgressHold::IdentityChanged) && asked->Some_0.1 is Ask && answered->Some_0.1 is Answer && unnamed is None);
    assert(first is Some && first->Some_0.0.hold is None && first->Some_0.0.next == turn + 1 && skipped is None && foreign->Some_0.0.hold == Some(ProgressHold::IdentityChanged) && usage->Some_0.0.latest_at == 5); // checks progress_step_rule with stale_turn_client::progress_rows in stale_turns::a_row_moves_the_turn_only_in_order_and_for_its_command
}

/// What one row says about an approval.
spec fn asks(change: RowChange<'_>, id: Seq<char>) -> bool {
    change matches RowChange::Ask(asked) && asked@ == id
}

spec fn answers(change: RowChange<'_>, id: Seq<char>) -> bool {
    change matches RowChange::Answer(answered) && answered@ == id
}

/// One of the first rows asks for this approval, and no later one of them answers it.
spec fn still_asked(changes: Seq<RowChange<'_>>, rows: int, id: Seq<char>) -> bool {
    exists|i: int| 0 <= i < rows && #[trigger] asks(changes[i], id) && forall|j: int| i < j < rows ==> !#[trigger] answers(changes[j], id)
}

/// A whole turn: it starts before its first row, and every stored row moves it by the rules. The checks can stop after any row.
spec fn turn_is_read(
    turn: u64, origin: &str, rows: Seq<ProgressRow<'_>>, states: Seq<ProgressState>, changes: Seq<RowChange<'_>>, tools: Seq<Seq<String>>, approvals: Seq<Seq<String>>,
) -> bool {
    &&& states.len() == rows.len() + 1 && changes.len() == rows.len() && tools.len() == rows.len() + 1 && approvals.len() == rows.len() + 1
    &&& progress_start_rule(turn, states[0]) && tools[0].len() == 0 && approvals[0].len() == 0
    &&& forall|r: int| 0 <= r < rows.len() ==> #[trigger] progress_step_rule(states[r], origin, rows[r], Some((states[r + 1], changes[r])))
    &&& forall|r: int| 0 <= r < rows.len() ==> work_after_rule(#[trigger] tools[r], approvals[r], changes[r], tools[r + 1], approvals[r + 1])
}

/// After any number of rows, exactly the approvals are open that were asked for and not answered later.
proof fn open_approvals_are_unanswered(
    turn: u64, origin: &str, rows: Seq<ProgressRow<'_>>, states: Seq<ProgressState>, changes: Seq<RowChange<'_>>, tools: Seq<Seq<String>>, approvals: Seq<Seq<String>>,
    read: int, id: Seq<char>,
)
    requires
        turn_is_read(turn, origin, rows, states, changes, tools, approvals),
        0 <= read <= rows.len(),
    ensures
        is_open(approvals[read], id) <==> still_asked(changes, read, id),
    decreases read,
{
    if read > 0 {
        let last = read - 1;
        open_approvals_are_unanswered(turn, origin, rows, states, changes, tools, approvals, last, id);
        assert(work_after_rule(tools[last], approvals[last], changes[last], tools[read], approvals[read]));
        if asks(changes[last], id) {
            assert(still_asked(changes, read, id));
        } else if answers(changes[last], id) {
            assert(!is_open(approvals[read], id));
            assert(!still_asked(changes, read, id));
        } else {
            assert(is_open(approvals[read], id) <==> is_open(approvals[last], id));
            if still_asked(changes, last, id) {
                let i = choose|i: int| 0 <= i < last && #[trigger] asks(changes[i], id) && forall|j: int| i < j < last ==> !#[trigger] answers(changes[j], id);
                assert(asks(changes[i], id));
                assert(still_asked(changes, read, id));
            }
            if still_asked(changes, read, id) {
                let i = choose|i: int| 0 <= i < read && #[trigger] asks(changes[i], id) && forall|j: int| i < j < read ==> !#[trigger] answers(changes[j], id);
                assert(asks(changes[i], id));
                assert(still_asked(changes, last, id));
            }
        }
    }
}

/// Kinds that end a turn, start another one or show a gap in the log.
spec fn holds_a_turn(kind: Seq<char>) -> bool {
    kind == "turn_started"@ || progress_result_kind(kind) || kind == "conversation_gap"@
}

/// A turn that nothing holds after any number of rows has no such row anywhere behind its start, and its rows have no gap.
proof fn nothing_held_it_before(
    turn: u64, origin: &str, rows: Seq<ProgressRow<'_>>, states: Seq<ProgressState>, changes: Seq<RowChange<'_>>, tools: Seq<Seq<String>>, approvals: Seq<Seq<String>>,
    read: int,
)
    requires
        turn_is_read(turn, origin, rows, states, changes, tools, approvals),
        0 <= read <= rows.len(),
    ensures
        states[read].turn == turn && states[read].next == turn + read,
        states[read].hold is None ==> forall|r: int| 0 < r < read ==> !holds_a_turn(#[trigger] rows[r].kind->Some_0@),
        states[read].hold is None && read > 0 ==> rows[0].kind->Some_0@ == "turn_started"@ && rows[0].turn == Some(turn) && rows[0].origin->Some_0@ == origin@,
    decreases read,
{
    if read > 0 {
        nothing_held_it_before(turn, origin, rows, states, changes, tools, approvals, read - 1);
        assert(progress_step_rule(states[read - 1], origin, rows[read - 1], Some((states[read], changes[read - 1]))));
    }
}

/// A turn that settles has no request without a later answer, at whatever place it stands.
proof fn a_settled_turn_has_no_open_request(
    turn: u64, origin: &str, rows: Seq<ProgressRow<'_>>, states: Seq<ProgressState>, changes: Seq<RowChange<'_>>, tools: Seq<Seq<String>>, approvals: Seq<Seq<String>>,
    at: int, id: Seq<char>,
)
    requires
        turn_is_read(turn, origin, rows, states, changes, tools, approvals),
        approvals[rows.len() as int].len() == 0,
        0 <= at < rows.len(),
        asks(changes[at], id),
    ensures
        exists|later: int| at < later < rows.len() && #[trigger] answers(changes[later], id),
{
    open_approvals_are_unanswered(turn, origin, rows, states, changes, tools, approvals, rows.len() as int, id);
    assert(!is_open(approvals[rows.len() as int], id));
    assert(asks(changes[at], id));
}

fn open_identities(one: &str, two: &str)
    requires one@ != two@,
{
    let mut open: Vec<String> = Vec::new();
    open_after(&mut open, one, true);
    open_after(&mut open, two, true);
    open_after(&mut open, one, true);
    let ghost both = open@;
    open_after(&mut open, one, false);
    let ghost left = open@;
    open_after(&mut open, two, false);
    proof { if open@.len() > 0 { assert(is_open(open@, open@[0]@)); } }
    assert(is_open(both, one@) && is_open(both, two@) && !is_open(left, one@) && is_open(left, two@) && open@.len() == 0); // checks open_after_rule with stale_turn_client::open_identities in stale_turns::only_a_later_answer_closes_an_approval
}

fn asked_approvals(
    one: &str, two: &str, turn: u64, Ghost(origin): Ghost<&str>, Ghost(rows): Ghost<Seq<ProgressRow<'_>>>, Ghost(states): Ghost<Seq<ProgressState>>, Ghost(changes): Ghost<Seq<RowChange<'_>>>, Ghost(tools): Ghost<Seq<Seq<String>>>, Ghost(approvals): Ghost<Seq<Seq<String>>>, Ghost(at): Ghost<int>, Ghost(id): Ghost<Seq<char>>,
)
    requires
        one@ != two@,
        turn_is_read(turn, origin, rows, states, changes, tools, approvals),
        0 <= at < rows.len(),
        asks(changes[at], id),
{
    let (mut running, mut asked): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    work_after(&mut running, &mut asked, RowChange::Ask(one));
    work_after(&mut running, &mut asked, RowChange::Start(one));
    work_after(&mut running, &mut asked, RowChange::Ask(two));
    work_after(&mut running, &mut asked, RowChange::Keep);
    work_after(&mut running, &mut asked, RowChange::Answer(two));
    let ghost waiting = asked@;
    work_after(&mut running, &mut asked, RowChange::Answer(one));
    work_after(&mut running, &mut asked, RowChange::Finish(one));
    proof {
        if asked@.len() > 0 { assert(is_open(asked@, asked@[0]@)); }
        if running@.len() > 0 { assert(is_open(running@, running@[0]@)); }
        nothing_held_it_before(turn, origin, rows, states, changes, tools, approvals, rows.len() as int);
        if approvals[rows.len() as int].len() == 0 {
            a_settled_turn_has_no_open_request(turn, origin, rows, states, changes, tools, approvals, at, id);
        }
    }
    let ghost settled = approvals[rows.len() as int].len() == 0 ==> exists|later: int| at < later < rows.len() && #[trigger] answers(changes[later], id);
    assert(is_open(waiting, one@) && !is_open(waiting, two@) && asked@.len() == 0 && running@.len() == 0 && settled); // checks work_after_rule with stale_turn_client::asked_approvals in stale_turns::only_a_later_answer_closes_an_approval
}

fn progress_quiet_time(turn: u64, hold: ProgressHold)
    requires 0 < turn < u64::MAX,
{
    let read = ProgressState { turn, next: turn + 1, latest_at: 10, hold: None };
    let none = OpenWork { tools: 0, approvals: 0 };
    let quiet = progress_quiet(read, turn, none, 25);
    let unread = progress_quiet(read, turn + 1, none, 25);
    let running = progress_quiet(read, turn, OpenWork { tools: 1, ..none }, 25);
    let asked = progress_quiet(read, turn, OpenWork { approvals: 1, ..none }, 25);
    let early = progress_quiet(read, turn, none, 9);
    let held = progress_quiet(ProgressState { hold: Some(hold), ..read }, turn, none, 25);
    assert(quiet == Ok::<u64, ProgressHold>(15) && unread is Err && running == Err::<u64, ProgressHold>(ProgressHold::ToolActive) && asked == Err::<u64, ProgressHold>(ProgressHold::ApprovalPending) && early is Err && held == Err::<u64, ProgressHold>(hold)); // checks progress_quiet_rule with stale_turn_client::progress_quiet_time in stale_turns::a_turn_is_quiet_only_after_its_whole_history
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

fn check_rests(read: u32)
    requires read > 0,
{
    let rounds = check_rest(read, 1_048_576);
    let unread = check_rest(0, 1_048_576);
    assert(unread == 0 && rounds * 1_048_576 < read && read <= (rounds + 1) * 1_048_576); // checks check_rest_rule with stale_turn_client::check_rests in stale_turns::a_check_rests_for_what_it_read_in_excess
}

fn visits_counted(first: bool, visit: Visit) {
    let whole = visit_counts(true, Visit::CutShort);
    let done = visit_counts(false, Visit::Checked);
    let passed = visit_counts(false, Visit::Passed);
    let cut_short = visit_counts(false, Visit::CutShort);
    let any = visit_counts(first, visit);
    assert(whole && done && passed && !cut_short && (any || (!first && visit is CutShort))); // checks visit_counts_rule with stale_turn_client::visits_counted in stale_turn_visits::a_check_cut_short_by_earlier_work_is_the_first_of_the_next_sweep
}

/// Where the scan of an unchanged list stands before each sweep. It starts again behind the last row.
spec fn place(start: int, turns: int, behind: Seq<usize>, sweep: int) -> int
    decreases sweep,
{
    if sweep <= 0 {
        start
    } else {
        let before = place(start, turns, behind, sweep - 1) + behind[sweep - 1];
        if before >= turns { 0 } else { before }
    }
}

/// Every sweep visits at least one row, no row behind the end of the list, and then leaves rows behind by the rule.
spec fn sweeps_follow(start: int, turns: int, visits: Seq<Seq<Visit>>, behind: Seq<usize>) -> bool {
    &&& 0 <= start < turns && behind.len() == visits.len()
    &&& forall|r: int| 0 <= r < visits.len() ==> #[trigger] left_behind_rule(visits[r], behind[r])
    &&& forall|r: int| 0 <= r < visits.len() ==> 0 < (#[trigger] visits[r]).len() <= turns - place(start, turns, behind, r)
}

/// This sweep has visited the turn, and the visit counts.
spec fn gives_visit(start: int, turns: int, visits: Seq<Seq<Visit>>, behind: Seq<usize>, sweep: int, turn: int) -> bool {
    let row = turn - place(start, turns, behind, sweep);
    0 <= row < behind[sweep] && has_counted(visits[sweep], row)
}

/// How many sweeps can pass before the one that visits this turn has ended.
spec fn sweeps_until(at: int, turns: int, turn: int) -> int {
    if turn >= at { turn - at + 1 } else { turns - at + turn + 1 }
}

/// Each sweep either visits the turn or comes closer to it, whatever its checks did.
proof fn a_sweep_moves_on(start: int, turns: int, visits: Seq<Seq<Visit>>, behind: Seq<usize>, sweep: int, turn: int)
    requires
        sweeps_follow(start, turns, visits, behind),
        0 <= sweep < visits.len(),
        0 <= turn < turns,
        0 <= place(start, turns, behind, sweep) < turns,
    ensures
        0 <= place(start, turns, behind, sweep + 1) < turns,
        gives_visit(start, turns, visits, behind, sweep, turn)
            || sweeps_until(place(start, turns, behind, sweep + 1), turns, turn) < sweeps_until(place(start, turns, behind, sweep), turns, turn),
{
    assert(left_behind_rule(visits[sweep], behind[sweep]));
    assert(visits[sweep].len() > 0);
    assert(has_counted(visits[sweep], 0));
    assert(behind[sweep] >= 1);
}

/// Every open turn gets a visit that counts within as many sweeps as the list has turns, whatever a slow one does.
proof fn every_turn_gets_its_visit(start: int, turns: int, visits: Seq<Seq<Visit>>, behind: Seq<usize>, turn: int)
    requires
        sweeps_follow(start, turns, visits, behind),
        visits.len() >= turns,
        0 <= turn < turns,
    ensures
        exists|r: int| 0 <= r < turns && #[trigger] gives_visit(start, turns, visits, behind, r, turn),
{
    if forall|r: int| 0 <= r < turns ==> !#[trigger] gives_visit(start, turns, visits, behind, r, turn) {
        let first = sweeps_until(start, turns, turn);
        assert(1 <= first <= turns);
        sweeps_count_down(start, turns, visits, behind, turn, first);
    }
}

proof fn sweeps_count_down(start: int, turns: int, visits: Seq<Seq<Visit>>, behind: Seq<usize>, turn: int, done: int)
    requires
        sweeps_follow(start, turns, visits, behind),
        0 <= done <= turns <= visits.len(),
        0 <= turn < turns,
        forall|r: int| 0 <= r < turns ==> !#[trigger] gives_visit(start, turns, visits, behind, r, turn),
    ensures
        0 <= place(start, turns, behind, done) < turns,
        sweeps_until(place(start, turns, behind, done), turns, turn) <= sweeps_until(start, turns, turn) - done,
        sweeps_until(place(start, turns, behind, done), turns, turn) >= 1,
    decreases done,
{
    if done > 0 {
        sweeps_count_down(start, turns, visits, behind, turn, done - 1);
        a_sweep_moves_on(start, turns, visits, behind, done - 1, turn);
        assert(!gives_visit(start, turns, visits, behind, done - 1, turn));
    }
}

/// A pass starts at the first row. Until the scan starts again, it has visited every turn, so each open one keeps its
/// reading. A visit that does not count is repeated before the end of the pass.
proof fn a_pass_visits_every_turn(turns: int, visits: Seq<Seq<Visit>>, behind: Seq<usize>, last: int, turn: int)
    requires
        sweeps_follow(0, turns, visits, behind),
        0 < last <= visits.len(),
        0 <= turn < turns,
        place(0, turns, behind, last) == 0,
    ensures
        exists|r: int| 0 <= r < last && #[trigger] gives_visit(0, turns, visits, behind, r, turn),
    decreases last,
{
    if forall|r: int| 0 <= r < last ==> !#[trigger] gives_visit(0, turns, visits, behind, r, turn) {
        before_the_turn(turns, visits, behind, last - 1, turn);
        assert(!gives_visit(0, turns, visits, behind, last - 1, turn));
        assert(left_behind_rule(visits[last - 1], behind[last - 1]));
        let row = turn - place(0, turns, behind, last - 1);
        assert(row < behind[last - 1]);
        assert(has_counted(visits[last - 1], row));
    }
}

/// As long as no sweep has visited the turn, the scan stands in front of it.
proof fn before_the_turn(turns: int, visits: Seq<Seq<Visit>>, behind: Seq<usize>, done: int, turn: int)
    requires
        sweeps_follow(0, turns, visits, behind),
        0 <= done < visits.len(),
        0 <= turn < turns,
        forall|r: int| 0 <= r < done ==> !#[trigger] gives_visit(0, turns, visits, behind, r, turn),
    ensures
        0 <= place(0, turns, behind, done) <= turn,
    decreases done,
{
    if done > 0 {
        before_the_turn(turns, visits, behind, done - 1, turn);
        assert(!gives_visit(0, turns, visits, behind, done - 1, turn));
        assert(left_behind_rule(visits[done - 1], behind[done - 1]));
        let row = turn - place(0, turns, behind, done - 1);
        assert(row < behind[done - 1] ==> has_counted(visits[done - 1], row));
    }
}

/// Such sweeps exist: a slow turn, the one behind it cut short, and then that one first.
proof fn two_sweeps_follow()
    ensures
        sweeps_follow(0, 2, seq![seq![Visit::Checked, Visit::CutShort], seq![Visit::CutShort]], seq![1usize, 1usize]),
{
    let visits = seq![seq![Visit::Checked, Visit::CutShort], seq![Visit::CutShort]];
    let behind = seq![1usize, 1usize];
    reveal_with_fuel(place, 3);
    assert(visits[0][0] is Checked);
    assert(!no_check_before(visits[0], 1));
    assert(place(0, 2, behind, 0) == 0 && place(0, 2, behind, 1) == 1);
    assert forall|r: int| 0 <= r < visits.len() implies #[trigger] left_behind_rule(visits[r], behind[r]) by {
        assert(r == 0 || r == 1);
    }
    assert forall|r: int| 0 <= r < visits.len() implies 0 < (#[trigger] visits[r]).len() <= 2 - place(0, 2, behind, r) by {
        assert(r == 0 || r == 1);
    }
}

/// One sweep as the scan runs it: the page, what was done with its rows, and where the next sweep starts.
fn sweep_from(at: usize, turns: usize, visits: &[Visit]) -> (next: usize)
    requires
        at < turns,
        0 < visits.len() <= turns - at,
    ensures
        exists|behind: usize| #[trigger] left_behind_rule(visits@, behind) && next == if at + behind >= turns { 0 } else { at + behind },
{
    let behind = left_behind(visits);
    proof { assert(has_counted(visits@, 0)); }
    let rows = turns - at;
    match owned_step(true, behind, rows) {
        OwnedStep::Restart => 0,
        OwnedStep::After { row } => at + row + 1,
        OwnedStep::Stay => { proof { assert(false); } at }
    }
}

/// A slow turn and the one behind it change places, and a list of any length is visited as a whole.
fn sweeps_take_turns(turns: usize, Ghost(visits): Ghost<Seq<Seq<Visit>>>, Ghost(behind): Ghost<Seq<usize>>, Ghost(start): Ghost<int>, Ghost(turn): Ghost<int>)
    requires
        sweeps_follow(start, turns as int, visits, behind),
        visits.len() >= turns,
        0 <= turn < turns,
{
    let second = sweep_from(0, 2, &[Visit::Checked, Visit::CutShort]);
    let again = sweep_from(1, 2, &[Visit::CutShort]);
    proof {
        every_turn_gets_its_visit(start, turns as int, visits, behind, turn);
        let pair = seq![Visit::Checked, Visit::CutShort];
        assert(pair[0] is Checked);
        assert(!has_counted(pair, 1));
        assert(has_counted(pair, 0));
    }
    assert(second == 1 && again == 0 && exists|r: int| 0 <= r < turns && #[trigger] gives_visit(start, turns as int, visits, behind, r, turn)); // checks left_behind_rule with stale_turn_client::sweeps_take_turns in stale_turn_visits::the_next_sweep_starts_with_the_first_turn_that_had_no_whole_visit
}

/// With a Stop a running tool no longer holds the turn, and an approval still does.
fn stopped_work(turn: u64, tools: usize, approvals: usize)
    requires 1 < turn < u64::MAX, tools > 0,
{
    let read = ProgressState { turn, next: (turn + 1) as u64, latest_at: 10, hold: None };
    let open = OpenWork { tools, approvals: 0 };
    let running = progress_quiet(read, turn, holding_work(open, false), 25);
    let stopped = progress_quiet(read, turn, holding_work(open, true), 25);
    let asked = holding_work(OpenWork { tools, approvals }, true);
    assert(running == Err::<u64, ProgressHold>(ProgressHold::ToolActive) && stopped == Ok::<u64, ProgressHold>(15) && asked.approvals == approvals); // checks holding_work_rule with stale_turn_client::stopped_work in stale_turns::a_requested_stop_ends_the_wait_for_a_tool
}

fn same_turns(agent: &str, command: &str, other: &str, turn: u64)
    requires other@ != agent@, other@ != command@, turn < u64::MAX,
{
    let key = TurnKey { agent, command, turn };
    let same = same_turn(key, key);
    let agents = same_turn(key, TurnKey { agent: other, ..key });
    let commands = same_turn(key, TurnKey { command: other, ..key });
    let turns = same_turn(key, TurnKey { turn: turn + 1, ..key });
    assert(same && !agents && !commands && !turns); // checks same_turn_rule with stale_turn_client::same_turns in stale_turns::a_turn_settles_only_on_its_own_complete_history
}

/// A turn that the check accepts as quiet is one that the settlement accepts, and never the other way round without its
/// own rows.
fn settled_histories(agent: &str, command: &str, other: &str, turn: u64, state: ProgressState, open: OpenWork, head: u64, now: u64)
    requires other@ != agent@, turn < 1000,
{
    let key = TurnKey { agent, command, turn };
    let none = OpenWork { tools: 0, approvals: 0 };
    let read = ProgressState { turn, next: turn + 5, latest_at: 3, hold: None };
    let whole = history_settles(key, read, none, key, turn + 4);
    let short = history_settles(key, read, none, key, turn + 5);
    let longer = history_settles(key, read, none, key, turn + 3);
    let foreign = history_settles(key, read, none, TurnKey { agent: other, ..key }, turn + 4);
    let asked = history_settles(key, read, OpenWork { approvals: 1, ..none }, key, turn + 4);
    let ended = history_settles(key, ProgressState { hold: Some(ProgressHold::CanonicalResult), ..read }, none, key, turn + 4);
    let quiet = progress_quiet(state, head, open, now);
    let settles = history_settles(key, state, open, key, head);
    assert(quiet is Ok && state.turn == turn && turn <= head ==> settles);
    assert(whole && !short && !longer && !foreign && !asked && !ended && (settles ==> state.next == head + 1 && open.approvals == 0)); // checks history_settles_rule with stale_turn_client::settled_histories in stale_turns::a_turn_settles_only_on_its_own_complete_history
}

fn history_pages(next: u64, head: u64)
    requires next <= head <= 1000,
{
    let first = history_page(None, next, head);
    let more = history_page(Some(next as i64), next, head);
    let after = history_page(Some(next as i64), next + 1, next + 1);
    let end = history_page(None, head + 1, head);
    let wide = history_page(None, next, u64::MAX);
    assert(first is Some && first->Some_0.first == next && first->Some_0.last == head && first->Some_0.limit == -128 && more is None && after is Some && end is None && wide is None); // checks history_page_rule with stale_turn_client::history_pages in stale_turns::a_page_goes_on_after_the_last_row_that_was_read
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


fn page_actions() {
    let retained = page_visit(VisitStep::RetainRest(Ordering::Greater));
    let ended = page_visit(VisitStep::RetainRest(Ordering::Equal));
    let elapsed = page_visit(VisitStep::RetainRest(Ordering::Less));
    assert(retained is KeepRest && ended is ExpireRest && elapsed is ExpireRest); // checks page_visit_rule as page_visit_expired_rest with stale_turn_client::page_actions in stale_turn_visits::clock_equality_ends_rest_and_closes_the_page definition of stale_turns::rules::page_visit
    let ready = page_visit(VisitStep::BeforeRow { ready: true, made: 0, limit: 1 });
    let unready = page_visit(VisitStep::BeforeRow { ready: false, made: 0, limit: 1 });
    let full = page_visit(VisitStep::BeforeRow { ready: true, made: 1, limit: 1 });
    let expired = page_visit(VisitStep::AtDeadline(Ordering::Equal));
    let passed_deadline = page_visit(VisitStep::AtDeadline(Ordering::Greater));
    let in_time = page_visit(VisitStep::AtDeadline(Ordering::Less));
    let missing = page_visit(VisitStep::Choice(false));
    let found = page_visit(VisitStep::Choice(true));
    let held = page_visit(VisitStep::Plan { available: false, resting: false });
    let resting = page_visit(VisitStep::Plan { available: true, resting: true });
    let available = page_visit(VisitStep::Plan { available: true, resting: false });
    let settled = page_visit(VisitStep::Checked(CheckEnd::Settled));
    let open = page_visit(VisitStep::Checked(CheckEnd::Open));
    let timed_out = page_visit(VisitStep::Checked(CheckEnd::OutOfTime));
    let partial: &[Visit] = &[Visit::Checked, Visit::CutShort, Visit::Checked];
    let rest = page_visit(VisitStep::Rest { counted: 2, visited: 2 });
    let keep = page_visit(VisitStep::Rest { counted: 1, visited: 3 });
    let advance = page_visit(VisitStep::EndPage(partial));
    assert(ready is ReadClock && in_time is Choose && found is ReadPlan && available is Check && unready is Stop); // checks page_visit_rule with stale_turn_client::page_actions in stale_turn_visits::a_page_ends_after_four_checks_or_without_authority
    assert(full is Stop); // checks page_visit_rule as page_visit_limit with stale_turn_client::page_actions in stale_turn_visits::a_page_ends_after_four_checks_or_without_authority definition of stale_turns::rules::page_visit
    assert(expired is Stop && passed_deadline is Stop); // checks page_visit_rule as page_visit_deadline with stale_turn_client::page_actions in stale_turn_visits::clock_equality_ends_rest_and_closes_the_page definition of stale_turns::rules::page_visit
    assert(missing is Pass); // checks page_visit_rule as page_visit_missing_choice with stale_turn_client::page_actions in stale_turn_visits::a_page_ends_after_four_checks_or_without_authority definition of stale_turns::rules::page_visit
    assert(held is MarkSeenAndPass); // checks page_visit_rule as page_visit_missing_plan with stale_turn_client::page_actions in stale_turn_visits::a_turn_that_its_row_holds_back_keeps_its_reading definition of stale_turns::rules::page_visit
    assert(resting is MarkSeenAndPass); // checks page_visit_rule as page_visit_resting_plan with stale_turn_client::page_actions in stale_turn_visits::a_resting_turn_keeps_its_reading_and_its_place definition of stale_turns::rules::page_visit
    assert(settled matches VisitAction::Record { visit: Visit::Checked, evict: true }); // checks page_visit_rule as page_visit_settled with stale_turn_client::page_actions in stale_turn_visits::a_turn_that_is_no_longer_open_here_loses_its_reading definition of stale_turns::rules::page_visit
    assert(open matches VisitAction::Record { visit: Visit::Checked, evict: false });
    assert(timed_out matches VisitAction::Record { visit: Visit::CutShort, evict: false });
    assert(rest is Rest);
    assert(!no_check_before(partial@, 1));
    assert(!has_counted(partial@, 1));
    assert(keep is Keep); // checks page_visit_rule as page_visit_no_rest with stale_turn_client::page_actions in stale_turn_visits::a_check_cut_short_by_earlier_work_is_the_first_of_the_next_sweep definition of stale_turns::rules::page_visit
    assert(advance matches VisitAction::Advance(behind) && behind == 1); // checks page_visit_rule as page_visit_prefix with stale_turn_client::page_actions in stale_turn_visits::the_next_sweep_starts_with_the_first_turn_that_had_no_whole_visit definition of stale_turns::rules::page_visit
}

}
