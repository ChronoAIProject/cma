//! What counts as progress of a turn, what a proof may read, and where the discovery scan continues.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// One database page of the discovery scan.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PAGE_ROWS: u32 = 128;

/// The queue of admitted turns that one page reads.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lane {
    #[default]
    InProgress,
    WaitingAction,
}

/// A failure without the private detail of its cause.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanFailure {
    Invalid,
    ProofBudget,
    Database,
    Evidence,
}

/// Why a quiet turn must not be settled.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressHold {
    IdentityChanged,
    CanonicalResult,
    OutputGap,
    HistoryUnavailable,
    ToolActive,
    ClockMismatch,
}

/// The turn that is being read and what its rows have shown so far.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProgressState {
    pub turn: u64,
    pub next: u64,
    pub latest_at: u64,
    pub hold: Option<ProgressHold>,
}

/// The stored fields of one row. A missing or foreign value stays absent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ProgressRow<'a> {
    pub seq: Option<u64>,
    pub kind: Option<&'a str>,
    pub at: Option<u64>,
    pub turn: Option<u64>,
    pub origin: Option<&'a str>,
    pub call: Option<&'a str>,
    pub status: Option<&'a str>,
}

/// What one row does to the set of running tools.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ToolChange<'a> {
    Keep,
    Start(&'a str),
    Finish(&'a str),
}

/// What is left of a proof budget after one charge.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetCharge {
    Invalid,
    Covered { left: i64 },
    Exhausted { left: i64 },
}

/// One charged row: its evidence, or the budget that an oversized row leaves.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetRow<T> {
    Evidence(T),
    Oversized { left: i64 },
}

/// The scheduling lease on the database clock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ScanLease {
    /// Comparison of the stored expiry with the clock when another replica may take the scan.
    pub take: &'static str,
    /// The same comparison while the holder may still store its position.
    pub keep: &'static str,
    pub milliseconds: i64,
}

/// Who holds the scan after a claim was written.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanClaim {
    Invalid,
    Held,
    Other,
}

/// The position that a finished page stores.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ScanMove<'a> {
    pub lane: Lane,
    pub after: Option<&'a str>,
    pub wrapped: bool,
}

/// The rows of one lane after an identity.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LanePage<'a> {
    pub status: &'static str,
    pub after: Option<(&'static str, &'a str)>,
    /// A negative limit closes the cursor after one batch.
    pub limit: i64,
}

/// The two comparisons that continue after one Agent and command order.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnedAfter<'a> {
    pub later_agent: (&'static str, &'a str),
    pub same_agent: &'a str,
    pub later_order: (&'static str, i64),
}

/// Where an owned lane continues after some rows of its page were examined.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnedStep {
    Restart,
    After { row: usize },
    Stay,
}

/// Which owned lanes have reached their end since the last full traversal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnedWraps {
    pub in_progress: bool,
    pub waiting_action: bool,
    pub complete: bool,
}

// Rule — Each failure has one public name of its own.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures scan_failure_name_rule(failure, name)))]
pub fn scan_failure_name(failure: ScanFailure) -> &'static str {
    match failure {
        ScanFailure::Invalid => "invalid_scan_state",
        ScanFailure::ProofBudget => "proof_byte_budget",
        ScanFailure::Database => "database_unavailable",
        ScanFailure::Evidence => "evidence_unavailable",
    }
}

// Rule — Only a stored number above zero is a position, a fence or a generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures positive_number_rule(value, result)))]
pub fn positive_number(value: Option<i64>) -> Option<u64> {
    match value {
        Some(value) if value > 0 => Some(value as u64),
        _ => None,
    }
}

// Rule — Each reason to hold a turn has one public name of its own.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures progress_hold_name_rule(hold, name)))]
pub fn progress_hold_name(hold: ProgressHold) -> &'static str {
    match hold {
        ProgressHold::IdentityChanged => "identity_changed",
        ProgressHold::CanonicalResult => "canonical_result",
        ProgressHold::OutputGap => "output_gap",
        ProgressHold::HistoryUnavailable => "history_unavailable",
        ProgressHold::ToolActive => "tool_active",
        ProgressHold::ClockMismatch => "clock_mismatch",
    }
}

// Rule — Rows are read without a gap. The first one must start this turn for this command. A later start or a
// result of this turn holds it, a gap holds it unless something already does, and only output or a tool moves its time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures progress_step_rule(state, origin, row, result)))]
pub fn progress_step<'a>(
    state: ProgressState,
    origin: &str,
    row: ProgressRow<'a>,
) -> Option<(ProgressState, ToolChange<'a>)> {
    let (Some(seq), Some(kind), Some(at)) = (row.seq, row.kind, row.at) else {
        return None;
    };
    if seq != state.next || state.next == u64::MAX {
        return None;
    }
    let mut after = ProgressState {
        turn: state.turn,
        next: state.next + 1,
        latest_at: state.latest_at,
        hold: state.hold,
    };
    let same_turn = match row.turn {
        Some(turn) => turn == state.turn,
        None => false,
    };
    if state.next == state.turn {
        let same_origin = match row.origin {
            Some(stored) => stored == origin,
            None => false,
        };
        if kind != "turn_started" || !same_turn || !same_origin {
            after.hold = Some(ProgressHold::IdentityChanged);
        }
        after.latest_at = at;
        return Some((after, ToolChange::Keep));
    }
    let latest_at = if at > state.latest_at {
        at
    } else {
        state.latest_at
    };
    if kind == "turn_started" {
        after.hold = Some(ProgressHold::IdentityChanged);
    } else if kind == "turn_completed" || kind == "turn_failed" || kind == "turn_interrupted" {
        if same_turn {
            after.hold = Some(ProgressHold::CanonicalResult);
        }
    } else if kind == "conversation_gap" {
        if state.hold.is_none() {
            after.hold = Some(ProgressHold::OutputGap);
        }
    } else if kind == "agent_message" || kind == "tool_output_reported" {
        after.latest_at = latest_at;
    } else if kind == "tool_call_started" || kind == "tool_call_updated" {
        let (Some(call), Some(status)) = (row.call, row.status) else {
            return None;
        };
        after.latest_at = latest_at;
        let tool = if status == "completed" || status == "failed" || status == "cancelled" {
            ToolChange::Finish(call)
        } else {
            ToolChange::Start(call)
        };
        return Some((after, tool));
    }
    Some((after, ToolChange::Keep))
}

// Rule — A turn is quiet since its last output only if every row up to the head was read, nothing holds it, no tool
// runs and the clock is not behind that output.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures progress_quiet_rule(state, head, running_tools, now, result)))]
pub fn progress_quiet(
    state: ProgressState,
    head: u64,
    running_tools: usize,
    now: u64,
) -> Result<u64, ProgressHold> {
    if state.turn == state.next || head == u64::MAX || head + 1 != state.next {
        return Err(ProgressHold::HistoryUnavailable);
    }
    if let Some(hold) = state.hold {
        return Err(hold);
    }
    if running_tools != 0 {
        return Err(ProgressHold::ToolActive);
    }
    if now < state.latest_at {
        return Err(ProgressHold::ClockMismatch);
    }
    Ok(now - state.latest_at)
}

// Rule — A charge needs a size above zero. What the budget cannot cover empties it, and no charge raises it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_charge_rule(remaining, bytes, result)))]
pub fn budget_charge(remaining: i64, bytes: i64) -> BudgetCharge {
    if bytes <= 0 {
        BudgetCharge::Invalid
    } else if remaining >= bytes {
        BudgetCharge::Covered {
            left: remaining - bytes,
        }
    } else {
        BudgetCharge::Exhausted { left: 0 }
    }
}

// Rule — A row may be transferred only up to the smaller of the remaining budget and the row limit.
#[cfg_attr(verus_keep_ghost, verus_spec(cap => ensures budget_transfer_cap_rule(remaining, row_cap, cap)))]
pub fn budget_transfer_cap(remaining: i64, row_cap: i64) -> i64 {
    if remaining < row_cap {
        remaining
    } else {
        row_cap
    }
}

/// The test that MongoDB applies to a whole row before it sends the row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransferPlan {
    pub within: &'static str,
    pub size: &'static str,
    pub row: &'static str,
    pub cap: i64,
    pub oversized: &'static str,
}

// Rule — Send a row only up to the smaller of the budget and the row limit, and leave a larger one out.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures transfer_plan_rule(remaining, row_cap, plan)))]
pub fn transfer_plan(remaining: i64, row_cap: i64) -> TransferPlan {
    TransferPlan {
        within: "$lte",
        size: "$bsonSize",
        row: "$$ROOT",
        cap: budget_transfer_cap(remaining, row_cap),
        oversized: "$$REMOVE",
    }
}

// Rule — A row that came back without its evidence was over the limit: it is no absent record and empties the budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_row_rule(evidence, result)))]
pub fn budget_row<T>(evidence: Option<T>) -> BudgetRow<T> {
    match evidence {
        Some(evidence) => BudgetRow::Evidence(evidence),
        None => BudgetRow::Oversized { left: 0 },
    }
}

// Rule — Each lane reads its own command status.
#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures lane_status_rule(lane, status)))]
pub fn lane_status(lane: Lane) -> &'static str {
    match lane {
        Lane::InProgress => "in_progress",
        Lane::WaitingAction => "waiting_action",
    }
}

// Rule — A stored lane is read back only from the exact name that its status has.
#[cfg_attr(verus_keep_ghost, verus_spec(lane => ensures stored_lane_rule(name, lane)))]
pub fn stored_lane(name: &str) -> Option<Lane> {
    if name == "in_progress" {
        Some(Lane::InProgress)
    } else if name == "waiting_action" {
        Some(Lane::WaitingAction)
    } else {
        None
    }
}

// Rule — The two lanes take turns.
#[cfg_attr(verus_keep_ghost, verus_spec(other => ensures other_lane_rule(lane, other)))]
pub fn other_lane(lane: Lane) -> Lane {
    match lane {
        Lane::InProgress => Lane::WaitingAction,
        Lane::WaitingAction => Lane::InProgress,
    }
}

// Rule — At every moment of the database clock either the holder keeps the scan or another replica may take it. The
// lease outlasts the ten-second worker deadline and ends before the next tick after 30 seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(lease => ensures scan_lease_rule(lease)))]
pub fn scan_lease() -> ScanLease {
    ScanLease {
        take: "$lte",
        keep: "$gt",
        milliseconds: 29_000,
    }
}

// Rule — A claim is ours only if the stored row has our schema and carries our token.
#[cfg_attr(verus_keep_ghost, verus_spec(claim => ensures scan_claim_rule(schema, expected, stored, token, claim)))]
pub fn scan_claim(
    schema: Option<i64>,
    expected: i64,
    stored: Option<&str>,
    token: &str,
) -> ScanClaim {
    match schema {
        Some(schema) if schema == expected => {}
        _ => return ScanClaim::Invalid,
    }
    match stored {
        Some(stored) if stored == token => ScanClaim::Held,
        _ => ScanClaim::Other,
    }
}

// Rule — The end of a lane starts the other one from its beginning, and only the end of the second lane completes a
// traversal. Otherwise the lane continues after the last examined row, or where it already was.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scan_move_rule(lane, eof, examined, after, result)))]
pub fn scan_move<'a>(
    lane: Lane,
    eof: bool,
    examined: Option<&'a str>,
    after: Option<&'a str>,
) -> ScanMove<'a> {
    if eof {
        return ScanMove {
            lane: other_lane(lane),
            after: None,
            wrapped: matches!(lane, Lane::WaitingAction),
        };
    }
    ScanMove {
        lane,
        after: match examined {
            Some(examined) => Some(examined),
            None => after,
        },
        wrapped: false,
    }
}

// Rule — A page reads one lane, strictly after the stored identity, in one batch of at most 128 rows.
#[cfg_attr(verus_keep_ghost, verus_spec(page => ensures lane_page_rule(lane, after, page)))]
pub fn lane_page(lane: Lane, after: Option<&str>) -> LanePage<'_> {
    LanePage {
        status: lane_status(lane),
        after: match after {
            Some(after) => Some(("$gt", after)),
            None => None,
        },
        limit: -(PAGE_ROWS as i64),
    }
}

// Rule — A page that is not full is the last one of its lane.
#[cfg_attr(verus_keep_ghost, verus_spec(last => ensures last_page_rule(rows, last)))]
pub fn last_page(rows: usize) -> bool {
    rows < PAGE_ROWS as usize
}

// Rule — An owned page continues with later Agents and with later commands of the same Agent, and repeats no row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owned_after_rule(agent, order, result)))]
pub fn owned_after(agent: &str, order: i64) -> OwnedAfter<'_> {
    OwnedAfter {
        later_agent: ("$gt", agent),
        same_agent: agent,
        later_order: ("$gt", order),
    }
}

/// The query for one page of an owned lane.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnedPage<'a> {
    pub status: &'static str,
    pub after: Option<OwnedAfter<'a>>,
    pub limit: i64,
}

// Rule — Without an Agent there is no query. Otherwise read one lane, and continue strictly after the last pair.
#[cfg_attr(verus_keep_ghost, verus_spec(page => ensures owned_page_rule(agents, lane, after, page)))]
pub fn owned_page(agents: usize, lane: Lane, after: Option<(&str, i64)>) -> Option<OwnedPage<'_>> {
    if agents == 0 {
        return None;
    }
    let after = match after {
        Some((agent, order)) => Some(owned_after(agent, order)),
        None => None,
    };
    Some(OwnedPage {
        status: lane_status(lane),
        after,
        limit: -(PAGE_ROWS as i64),
    })
}

// Rule — A lane starts again only when every row of its last page was examined. Otherwise it continues after the last
// examined row and never skips one that was not examined.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures owned_step_rule(eof, examined, rows, step)))]
pub fn owned_step(eof: bool, examined: usize, rows: usize) -> OwnedStep {
    if eof && examined == rows {
        OwnedStep::Restart
    } else if examined > 0 && examined <= rows {
        OwnedStep::After { row: examined - 1 }
    } else {
        OwnedStep::Stay
    }
}

// Rule — A full traversal needs the end of both lanes, and then both start to count again.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owned_wraps_rule(in_progress, waiting_action, lane, step, result)))]
pub fn owned_wraps(
    in_progress: bool,
    waiting_action: bool,
    lane: Lane,
    step: OwnedStep,
) -> OwnedWraps {
    let restarted = matches!(step, OwnedStep::Restart);
    let in_progress = in_progress || (restarted && matches!(lane, Lane::InProgress));
    let waiting_action = waiting_action || (restarted && matches!(lane, Lane::WaitingAction));
    let complete = in_progress && waiting_action;
    OwnedWraps {
        in_progress: in_progress && !complete,
        waiting_action: waiting_action && !complete,
        complete,
    }
}

/// The read options of one point read inside or outside a proof budget.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointRead {
    pub snapshot: bool,
    pub transfer: Option<TransferPlan>,
}

// Rule — Ask for the snapshot exactly when the caller does. Only a budget limits the transfer, before the row is sent.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures point_read_rule(snapshot, remaining, row_cap, read)))]
pub fn point_read(snapshot: bool, remaining: Option<i64>, row_cap: i64) -> PointRead {
    PointRead {
        snapshot,
        transfer: match remaining {
            Some(remaining) => Some(transfer_plan(remaining, row_cap)),
            None => None,
        },
    }
}

/// What the reader does with the answer of a point read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointRow<B, T> {
    Missing,
    Plain(T),
    Charged(B, T),
}

// Rule — A missing row stays absent and costs nothing. A row is charged exactly when the task has a budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures point_row_rule(budget, row, result)))]
pub fn point_row<B, T>(budget: Option<B>, row: Option<T>) -> PointRow<B, T> {
    match (budget, row) {
        (_, None) => PointRow::Missing,
        (Some(budget), Some(row)) => PointRow::Charged(budget, row),
        (None, Some(row)) => PointRow::Plain(row),
    }
}

/// The six texts that one progress row returns.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressText {
    At,
    Kind,
    Origin,
    Call,
    Status,
    Approval,
}

/// The test that MongoDB applies to one stored value before it returns the text.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextGate {
    pub path: &'static str,
    pub same: &'static str,
    pub type_of: &'static str,
    pub text: &'static str,
    pub within: &'static str,
    pub size: &'static str,
    pub max_bytes: i32,
}

// Rule — Return a stored value only when it is a text of at most 64 bytes, or 256 bytes for an identity.
#[cfg_attr(verus_keep_ghost, verus_spec(gate => ensures progress_text_rule(field, gate)))]
pub fn progress_text(field: ProgressText) -> TextGate {
    let (path, max_bytes) = match field {
        ProgressText::At => ("$record.appended_at", 64),
        ProgressText::Kind => ("$record.kind.type", 64),
        ProgressText::Origin => ("$record.kind.origin_key", 256),
        ProgressText::Call => ("$record.kind.call_id", 256),
        ProgressText::Status => ("$record.kind.status", 64),
        ProgressText::Approval => ("$record.kind.approval_id", 256),
    };
    TextGate {
        path,
        same: "$eq",
        type_of: "$type",
        text: "string",
        within: "$lte",
        size: "$strLenBytes",
        max_bytes,
    }
}

// Rule — A turn starts before its own first row, without an output time and without a hold.
#[cfg_attr(verus_keep_ghost, verus_spec(state => ensures progress_start_rule(turn, state)))]
pub fn progress_start(turn: u64) -> ProgressState {
    ProgressState {
        turn,
        next: turn,
        latest_at: 0,
        hold: None,
    }
}
