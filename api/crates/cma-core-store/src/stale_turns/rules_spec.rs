verus! {

pub open spec fn scan_failure_name_rule(failure: ScanFailure, name: &str) -> bool {
    name@ == match failure {
        ScanFailure::Invalid => "invalid_scan_state"@,
        ScanFailure::ProofBudget => "proof_byte_budget"@,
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
        if row.turn == Some(state.turn) { Some(ProgressHold::CanonicalResult) } else { state.hold }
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

pub open spec fn progress_step_rule<'a>(
    state: ProgressState, origin: &str, row: ProgressRow<'a>, result: Option<(ProgressState, ToolChange<'a>)>,
) -> bool {
    let first = state.next == state.turn;
    let readable = row.kind is Some && row.at is Some && row.seq == Some(state.next) && state.next < u64::MAX;
    let tool = !first && progress_uses_tool(row.kind->Some_0@);
    if !readable || (tool && (row.call is None || row.status is None)) {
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
                ToolChange::Finish(call) => ended && call@ == row.call->Some_0@,
                ToolChange::Start(call) => !ended && call@ == row.call->Some_0@,
                ToolChange::Keep => false,
            }
        } else {
            result->Some_0.1 is Keep
        }
    }
}

pub open spec fn progress_quiet_rule(
    state: ProgressState, head: u64, running_tools: usize, now: u64, result: Result<u64, ProgressHold>,
) -> bool {
    result == if state.turn == state.next || head + 1 != state.next {
        Err(ProgressHold::HistoryUnavailable)
    } else if state.hold is Some {
        Err(state.hold->Some_0)
    } else if running_tools != 0 {
        Err(ProgressHold::ToolActive)
    } else if now < state.latest_at {
        Err(ProgressHold::ClockMismatch)
    } else {
        Ok((now - state.latest_at) as u64)
    }
}

pub open spec fn budget_charge_rule(remaining: i64, bytes: i64, result: BudgetCharge) -> bool {
    match result {
        BudgetCharge::Invalid => bytes <= 0,
        BudgetCharge::Covered { left } => 0 < bytes <= remaining && left == remaining - bytes,
        BudgetCharge::Exhausted { left } => 0 < bytes && remaining < bytes && left == 0,
    }
}

pub open spec fn budget_transfer_cap_rule(remaining: i64, row_cap: i64, cap: i64) -> bool {
    cap <= remaining && cap <= row_cap && (cap == remaining || cap == row_cap)
}

pub open spec fn budget_row_rule<T>(evidence: Option<T>, result: BudgetRow<T>) -> bool {
    match result {
        BudgetRow::Evidence(kept) => evidence == Some(kept),
        BudgetRow::Oversized { left } => evidence is None && left == 0,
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

pub open spec fn transfer_plan_rule(remaining: i64, row_cap: i64, plan: TransferPlan) -> bool {
    &&& plan.within@ == "$lte"@
    &&& plan.size@ == "$bsonSize"@
    &&& plan.row@ == "$$ROOT"@
    &&& plan.oversized@ == "$$REMOVE"@
    &&& budget_transfer_cap_rule(remaining, row_cap, plan.cap)
}

pub open spec fn point_read_rule(
    snapshot: bool, remaining: Option<i64>, row_cap: i64, read: PointRead,
) -> bool {
    &&& read.snapshot == snapshot
    &&& match read.transfer {
        None => remaining is None,
        Some(plan) => remaining is Some && transfer_plan_rule(remaining->Some_0, row_cap, plan),
    }
}

pub open spec fn point_row_rule<B, T>(budget: Option<B>, row: Option<T>, result: PointRow<B, T>) -> bool {
    match result {
        PointRow::Missing => row is None,
        PointRow::Plain(value) => budget is None && row == Some(value),
        PointRow::Charged(charged, value) => budget == Some(charged) && row == Some(value),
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
