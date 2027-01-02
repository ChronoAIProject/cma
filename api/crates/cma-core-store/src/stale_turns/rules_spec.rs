verus! {

pub open spec fn scan_failure_name_rule(failure: ScanFailure, name: &str) -> bool {
    name@ == match failure {
        ScanFailure::Invalid => "invalid_scan_state"@,
        ScanFailure::Database => "database_unavailable"@,
        ScanFailure::Evidence => "evidence_unavailable"@,
    }
}

pub open spec fn positive_number_rule(value: Option<i64>, result: Option<u64>) -> bool {
    match result {
        Some(number) => value is Some && value->Some_0 > 0 && number as int == value->Some_0 as int,
        None => value is None || value->Some_0 <= 0,
    }
}

pub open spec fn progress_hold_name_rule(hold: ProgressHold, name: &str) -> bool {
    name@ == match hold {
        ProgressHold::IdentityChanged => "identity_changed"@,
        ProgressHold::CanonicalResult => "canonical_result"@,
        ProgressHold::OutputGap => "output_gap"@,
        ProgressHold::HistoryUnavailable => "history_unavailable"@,
        ProgressHold::ToolActive => "tool_active"@,
        ProgressHold::ApprovalPending => "approval_pending"@,
        ProgressHold::ClockMismatch => "clock_mismatch"@,
    }
}

pub open spec fn progress_result_kind(kind: Seq<char>) -> bool {
    kind == "turn_completed"@ || kind == "turn_failed"@ || kind == "turn_interrupted"@
}

pub open spec fn progress_tool_kind(kind: Seq<char>) -> bool {
    kind == "tool_call_started"@ || kind == "tool_call_updated"@
}

pub open spec fn progress_output_kind(kind: Seq<char>) -> bool {
    kind == "agent_message"@ || kind == "tool_output_reported"@
}

/// The rows that a turn can continue with. The first row has its own test.
pub open spec fn progress_later_hold(state: ProgressState, row: ProgressRow<'_>) -> Option<ProgressHold> {
    let kind = row.kind->Some_0@;
    if kind == "turn_started"@ {
        Some(ProgressHold::IdentityChanged)
    } else if progress_result_kind(kind) {
        if row.turn == Some(state.turn) { Some(ProgressHold::CanonicalResult) } else { Some(ProgressHold::IdentityChanged) }
    } else if kind == "conversation_gap"@ && state.hold is None {
        Some(ProgressHold::OutputGap)
    } else {
        state.hold
    }
}

/// Whether the kinds that come before output and tools in the reading order do not apply.
pub open spec fn progress_moves_time(kind: Seq<char>) -> bool {
    &&& kind != "turn_started"@ && !progress_result_kind(kind) && kind != "conversation_gap"@
    &&& progress_output_kind(kind) || progress_tool_kind(kind)
}

pub open spec fn progress_uses_tool(kind: Seq<char>) -> bool {
    progress_moves_time(kind) && !progress_output_kind(kind)
}

pub open spec fn progress_approval_kind(kind: Seq<char>) -> bool {
    kind == "approval_requested"@ || kind == "approval_resolved"@
}

pub open spec fn progress_step_rule<'a>(
    state: ProgressState, origin: &str, row: ProgressRow<'a>, result: Option<(ProgressState, RowChange<'a>)>,
) -> bool {
    let first = state.next == state.turn;
    let readable = row.kind is Some && row.at is Some && row.seq == Some(state.next) && state.next < u64::MAX;
    let tool = !first && progress_uses_tool(row.kind->Some_0@);
    let approval = !first && progress_approval_kind(row.kind->Some_0@);
    if !readable || (tool && (row.call is None || row.status is None)) || (approval && row.approval is None) {
        result is None
    } else {
        &&& result is Some
        &&& result->Some_0.0.turn == state.turn
        &&& result->Some_0.0.next == state.next + 1
        &&& result->Some_0.0.hold == if first {
            if row.kind->Some_0@ == "turn_started"@ && row.turn == Some(state.turn)
                && row.origin is Some && row.origin->Some_0@ == origin@ { state.hold } else {
                Some(ProgressHold::IdentityChanged)
            }
        } else {
            progress_later_hold(state, row)
        }
        &&& result->Some_0.0.latest_at == if first {
            row.at->Some_0
        } else if progress_moves_time(row.kind->Some_0@) && row.at->Some_0 > state.latest_at {
            row.at->Some_0
        } else {
            state.latest_at
        }
        &&& if tool {
            let ended = row.status->Some_0@ == "completed"@ || row.status->Some_0@ == "failed"@
                || row.status->Some_0@ == "cancelled"@;
            match result->Some_0.1 {
                RowChange::Finish(call) => ended && call@ == row.call->Some_0@,
                RowChange::Start(call) => !ended && call@ == row.call->Some_0@,
                _ => false,
            }
        } else if approval {
            match result->Some_0.1 {
                RowChange::Ask(asked) => row.kind->Some_0@ == "approval_requested"@ && asked@ == row.approval->Some_0@,
                RowChange::Answer(answered) => row.kind->Some_0@ == "approval_resolved"@ && answered@ == row.approval->Some_0@,
                _ => false,
            }
        } else {
            result->Some_0.1 is Keep
        }
    }
}

/// The list names this identity.
pub open spec fn is_open(open: Seq<String>, id: Seq<char>) -> bool {
    exists|i: int| 0 <= i < open.len() && #[trigger] open[i]@ == id
}

pub open spec fn open_after_rule(before: Seq<String>, id: Seq<char>, opens: bool, after: Seq<String>) -> bool {
    forall|other: Seq<char>| #[trigger] is_open(after, other) <==> if other == id { opens } else { is_open(before, other) }
}

/// Removing the entry at this place by the last one takes away at most its own identity.
proof fn others_stay_open(before: Seq<String>, at: int, after: Seq<String>, other: Seq<char>)
    requires 0 <= at < before.len(), after == before.update(at, before.last()).drop_last(), other != before[at]@,
    ensures is_open(after, other) <==> is_open(before, other),
{
    if is_open(before, other) {
        let i = choose|i: int| 0 <= i < before.len() && #[trigger] before[i]@ == other;
        assert(after[if i == before.len() - 1 { at } else { i }]@ == other);
    }
    if is_open(after, other) {
        let i = choose|i: int| 0 <= i < after.len() && #[trigger] after[i]@ == other;
        assert(before[if i == at { before.len() - 1 } else { i }]@ == other);
    }
}
proof fn one_more_is_open(before: Seq<String>, added: String, other: Seq<char>)
    ensures is_open(before.push(added), other) <==> added@ == other || is_open(before, other),
{
    let after = before.push(added);
    assert(after[before.len() as int] == added);
    if is_open(before, other) {
        let i = choose|i: int| 0 <= i < before.len() && #[trigger] before[i]@ == other;
        assert(after[i]@ == other);
    }
    if is_open(after, other) {
        let i = choose|i: int| 0 <= i < after.len() && #[trigger] after[i]@ == other;
        if i < before.len() { assert(before[i]@ == other); }
    }
}

pub open spec fn work_after_rule(
    tools: Seq<String>, approvals: Seq<String>, change: RowChange<'_>, tools_after: Seq<String>, approvals_after: Seq<String>,
) -> bool {
    match change {
        RowChange::Keep => tools_after == tools && approvals_after == approvals,
        RowChange::Start(call) => open_after_rule(tools, call@, true, tools_after) && approvals_after == approvals,
        RowChange::Finish(call) => open_after_rule(tools, call@, false, tools_after) && approvals_after == approvals,
        RowChange::Ask(id) => open_after_rule(approvals, id@, true, approvals_after) && tools_after == tools,
        RowChange::Answer(id) => open_after_rule(approvals, id@, false, approvals_after) && tools_after == tools,
    }
}

pub open spec fn progress_quiet_rule(
    state: ProgressState, head: u64, open: OpenWork, now: u64, result: Result<u64, ProgressHold>,
) -> bool {
    result == if state.turn == state.next || head + 1 != state.next {
        Err(ProgressHold::HistoryUnavailable)
    } else if state.hold is Some {
        Err(state.hold->Some_0)
    } else if open.tools != 0 {
        Err(ProgressHold::ToolActive)
    } else if open.approvals != 0 {
        Err(ProgressHold::ApprovalPending)
    } else if now < state.latest_at {
        Err(ProgressHold::ClockMismatch)
    } else {
        Ok((now - state.latest_at) as u64)
    }
}

pub open spec fn holding_work_rule(open: OpenWork, stop_requested: bool, holds: OpenWork) -> bool {
    &&& holds.tools == if stop_requested { 0 } else { open.tools }
    &&& holds.approvals == open.approvals
}

pub open spec fn same_turn_rule(read: TurnKey<'_>, asked: TurnKey<'_>, same: bool) -> bool {
    same <==> read.agent@ == asked.agent@ && read.command@ == asked.command@ && read.turn == asked.turn
}

/// Every row from the first one of the turn up to the head was read, and none of them keeps it open or has ended it.
pub open spec fn history_is_complete(state: ProgressState, open: OpenWork, turn: u64, head: u64) -> bool {
    &&& state.turn == turn && turn <= head && state.next == head + 1
    &&& state.hold is None
    &&& open.approvals == 0
}

pub open spec fn history_settles_rule(
    read: TurnKey<'_>, state: ProgressState, open: OpenWork, asked: TurnKey<'_>, head: u64, settles: bool,
) -> bool {
    settles <==> same_turn_rule(read, asked, true) && history_is_complete(state, open, asked.turn, head)
}

pub open spec fn history_page_rule(before: Option<i64>, next: u64, head: u64, page: Option<HistoryPage>) -> bool {
    match page {
        None => next > head || head > i64::MAX || (before is Some && before->Some_0 == next),
        Some(page) => {
            &&& next <= head <= i64::MAX && !(before is Some && before->Some_0 == next)
            &&& page.first == next && page.last == head && page.limit == -128
        },
    }
}

pub open spec fn lane_name(lane: Lane) -> Seq<char> {
    match lane {
        Lane::InProgress => "in_progress"@,
        Lane::WaitingAction => "waiting_action"@,
    }
}

pub open spec fn lane_status_rule(lane: Lane, status: &str) -> bool {
    status@ == lane_name(lane)
}

pub open spec fn stored_lane_rule(name: &str, lane: Option<Lane>) -> bool {
    match lane {
        Some(lane) => name@ == lane_name(lane),
        None => name@ != lane_name(Lane::InProgress) && name@ != lane_name(Lane::WaitingAction),
    }
}

pub open spec fn other_lane_rule(lane: Lane, other: Lane) -> bool {
    other == match lane {
        Lane::InProgress => Lane::WaitingAction,
        Lane::WaitingAction => Lane::InProgress,
    }
}

pub open spec fn scan_lease_rule(lease: ScanLease) -> bool {
    lease.take@ == "$lte"@ && lease.keep@ == "$gt"@ && lease.milliseconds == 29_000
}

pub open spec fn scan_claim_rule(
    schema: Option<i64>, expected: i64, stored: Option<&str>, token: &str, claim: ScanClaim,
) -> bool {
    match claim {
        ScanClaim::Invalid => schema != Some(expected),
        ScanClaim::Held => schema == Some(expected) && stored is Some && stored->Some_0@ == token@,
        ScanClaim::Other => schema == Some(expected) && (stored is None || stored->Some_0@ != token@),
    }
}

pub open spec fn scan_text(value: Option<&str>) -> Option<Seq<char>> {
    match value {
        Some(text) => Some(text@),
        None => None,
    }
}

pub open spec fn scan_move_rule(
    lane: Lane, eof: bool, examined: Option<&str>, after: Option<&str>, result: ScanMove<'_>,
) -> bool {
    if eof {
        other_lane_rule(lane, result.lane) && result.after is None && result.wrapped == (lane is WaitingAction)
    } else {
        &&& result.lane == lane && !result.wrapped
        &&& scan_text(result.after) == if examined is Some { scan_text(examined) } else { scan_text(after) }
    }
}

pub open spec fn lane_page_rule(lane: Lane, after: Option<&str>, page: LanePage<'_>) -> bool {
    &&& page.status@ == lane_name(lane)
    &&& page.limit == -128
    &&& match page.after {
        Some((operator, identity)) => operator@ == "$gt"@ && after is Some && identity@ == after->Some_0@,
        None => after is None,
    }
}

pub open spec fn last_page_rule(rows: usize, last: bool) -> bool {
    last == (rows < 128)
}

pub open spec fn owned_after_rule(agent: &str, order: i64, result: OwnedAfter<'_>) -> bool {
    &&& result.later_agent.0@ == "$gt"@ && result.later_agent.1@ == agent@
    &&& result.same_agent@ == agent@
    &&& result.later_order.0@ == "$gt"@ && result.later_order.1 == order
}

pub open spec fn owned_step_rule(eof: bool, examined: usize, rows: usize, step: OwnedStep) -> bool {
    match step {
        OwnedStep::Restart => eof && examined == rows,
        OwnedStep::After { row } => !(eof && examined == rows) && row < rows && row + 1 == examined,
        OwnedStep::Stay => !(eof && examined == rows) && (examined == 0 || examined > rows),
    }
}

pub open spec fn owned_wraps_rule(
    in_progress: bool, waiting_action: bool, lane: Lane, step: OwnedStep, result: OwnedWraps,
) -> bool {
    let first = in_progress || (step is Restart && lane is InProgress);
    let second = waiting_action || (step is Restart && lane is WaitingAction);
    &&& result.complete == (first && second)
    &&& result.in_progress == (first && !second)
    &&& result.waiting_action == (second && !first)
}

pub open spec fn owned_page_rule(
    agents: usize, lane: Lane, after: Option<(&str, i64)>, page: Option<OwnedPage<'_>>,
) -> bool {
    match page {
        None => agents == 0,
        Some(page) => {
            &&& agents > 0
            &&& page.status@ == lane_name(lane)
            &&& page.limit == -128
            &&& match page.after {
                None => after is None,
                Some(next) => after is Some && owned_after_rule(after->Some_0.0, after->Some_0.1, next),
            }
        },
    }
}

pub open spec fn check_rest_rule(read: u32, ordinary: u32, rounds: u32) -> bool {
    rounds as int == if ordinary == 0 || read == 0 { 0 } else { (read - 1) / ordinary as int }
}

pub open spec fn visit_counts_rule(first: bool, visit: Visit, counts: bool) -> bool {
    counts == (first || !(visit is CutShort))
}

/// No row before this one has used time of the sweep.
pub open spec fn no_check_before(visits: Seq<Visit>, row: int) -> bool {
    forall|i: int| 0 <= i < row ==> #[trigger] visits[i] is Passed
}

pub open spec fn has_counted(visits: Seq<Visit>, row: int) -> bool {
    visits[row] is CutShort ==> no_check_before(visits, row)
}

pub open spec fn left_behind_rule(visits: Seq<Visit>, behind: usize) -> bool {
    &&& behind <= visits.len()
    &&& forall|i: int| 0 <= i < behind ==> #[trigger] has_counted(visits, i)
    &&& behind < visits.len() ==> !has_counted(visits, behind as int)
}

pub open spec fn page_visit_rule(step: VisitStep<'_>, action: VisitAction) -> bool {
    match step {
        VisitStep::RetainRest(ordering) => if ordering == Ordering::Greater { action is KeepRest } else { action is ExpireRest },
        VisitStep::BeforeRow { ready, made, limit } =>
            (action is ReadClock && ready && made != limit) || (action is Stop && (!ready || made == limit)),
        VisitStep::AtDeadline(ordering) => if ordering == Ordering::Less { action is Choose } else { action is Stop },
        VisitStep::Choice(found) => if found { action is ReadPlan } else { action is Pass },
        VisitStep::Plan { available, resting } =>
            if available && !resting { action is Check } else { action is MarkSeenAndPass },
        VisitStep::Checked(end) => {
            &&& action matches VisitAction::Record { visit, evict }
            &&& evict == (end is Settled)
            &&& if end is OutOfTime { visit is CutShort } else { visit is Checked }
        },
        VisitStep::Rest { counted, visited } => if counted == visited { action is Rest } else { action is Keep },
        VisitStep::EndPage(visits) => action matches VisitAction::Advance(behind) && left_behind_rule(visits@, behind),
    }
}

pub open spec fn progress_start_rule(turn: u64, state: ProgressState) -> bool {
    &&& state.turn == turn
    &&& state.next == turn
    &&& state.latest_at == 0
    &&& state.hold is None
}

pub open spec fn progress_text_path(field: ProgressText) -> Seq<char> {
    match field {
        ProgressText::At => "$record.appended_at"@,
        ProgressText::Kind => "$record.kind.type"@,
        ProgressText::Origin => "$record.kind.origin_key"@,
        ProgressText::Call => "$record.kind.call_id"@,
        ProgressText::Status => "$record.kind.status"@,
        ProgressText::Approval => "$record.kind.approval_id"@,
    }
}

pub open spec fn progress_text_rule(field: ProgressText, gate: TextGate) -> bool {
    let identity = field is Origin || field is Call || field is Approval;
    &&& gate.path@ == progress_text_path(field)
    &&& gate.same@ == "$eq"@ && gate.type_of@ == "$type"@ && gate.text@ == "string"@
    &&& gate.within@ == "$lte"@ && gate.size@ == "$strLenBytes"@
    &&& gate.max_bytes == (if identity { 256int } else { 64int })
}

}
