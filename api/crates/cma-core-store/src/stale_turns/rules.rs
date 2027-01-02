//! What counts as progress of a turn, how far its log was read, and where the discovery scan continues.

use std::cmp::Ordering;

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
    ApprovalPending,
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
    pub approval: Option<&'a str>,
}

/// What one row does to the running tools and the open approvals.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum RowChange<'a> {
    Keep,
    Start(&'a str),
    Finish(&'a str),
    Ask(&'a str),
    Answer(&'a str),
}

/// How many tools still run and how many approvals are still open.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenWork {
    pub tools: usize,
    pub approvals: usize,
}

/// One turn of one Agent and the command that started it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct TurnKey<'a> {
    pub agent: &'a str,
    pub command: &'a str,
    pub turn: u64,
}

/// The next rows of a turn, in one batch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryPage {
    pub first: i64,
    pub last: i64,
    /// A negative limit closes the cursor after one batch.
    pub limit: i64,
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

/// What a sweep did with one row of its page.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visit {
    /// The row has no turn that needs a check now.
    Passed,
    /// The check has come to its end.
    Checked,
    /// The time of the sweep was over before the check was.
    CutShort,
}

/// How one check has ended.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckEnd {
    /// The turn has ended.
    Settled,
    /// The turn stays open.
    Open,
    /// The time of the sweep was over before the check was.
    OutOfTime,
}

/// The fact available at each point of visiting the page. Effects between points remain with the caller.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum VisitStep<'a> {
    RetainRest(Ordering),
    BeforeRow {
        ready: bool,
        made: usize,
        limit: usize,
    },
    AtDeadline(Ordering),
    Choice(bool),
    Plan {
        available: bool,
        resting: bool,
    },
    Checked(CheckEnd),
    Rest {
        counted: usize,
        visited: usize,
    },
    EndPage(&'a [Visit]),
}

/// The next action of the page, including whether to update the saved reading.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VisitAction {
    KeepRest,
    ExpireRest,
    Stop,
    ReadClock,
    Choose,
    Pass,
    ReadPlan,
    MarkSeenAndPass,
    Check,
    Record { visit: Visit, evict: bool },
    Keep,
    Rest,
    Advance(usize),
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
        ProgressHold::ApprovalPending => "approval_pending",
        ProgressHold::ClockMismatch => "clock_mismatch",
    }
}

// Rule — Rows are read without a gap. The first one must start this turn for this command. A later start or the
// result of any turn holds it, a gap holds it unless something already does, and only output or a tool moves its time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures progress_step_rule(state, origin, row, result)))]
pub fn progress_step<'a>(
    state: ProgressState,
    origin: &str,
    row: ProgressRow<'a>,
) -> Option<(ProgressState, RowChange<'a>)> {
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
        return Some((after, RowChange::Keep));
    }
    let latest_at = if at > state.latest_at {
        at
    } else {
        state.latest_at
    };
    if kind == "turn_started" {
        after.hold = Some(ProgressHold::IdentityChanged);
    } else if kind == "turn_completed" || kind == "turn_failed" || kind == "turn_interrupted" {
        after.hold = if same_turn {
            Some(ProgressHold::CanonicalResult)
        } else {
            Some(ProgressHold::IdentityChanged)
        };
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
            RowChange::Finish(call)
        } else {
            RowChange::Start(call)
        };
        return Some((after, tool));
    } else if kind == "approval_requested" || kind == "approval_resolved" {
        let Some(approval) = row.approval else {
            return None;
        };
        let change = if kind == "approval_requested" {
            RowChange::Ask(approval)
        } else {
            RowChange::Answer(approval)
        };
        return Some((after, change));
    }
    Some((after, RowChange::Keep))
}

// Rule — An opened identity is in the list, and a closed one is not. Every other identity stays as it was.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures open_after_rule(old(open)@, id@, opens, final(open)@)))]
pub fn open_after(open: &mut Vec<String>, id: &str, opens: bool) {
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            at <= open.len(),
            forall|i: int| 0 <= i < at ==> #[trigger] open@[i]@ != id@,
            opens ==> open@ == old(open)@,
            forall|other: Seq<char>| other != id@ ==> (#[trigger] is_open(open@, other) <==> is_open(old(open)@, other)),
        decreases open.len() - at
    ))]
    while at < open.len() {
        if open[at].as_str() != id {
            at += 1;
        } else if opens {
            #[cfg(verus_keep_ghost)]
            proof! { assert(is_open(open@, id@)); }
            return;
        } else {
            #[cfg(verus_keep_ghost)]
            proof_decl! { let ghost before = open@; }
            open.swap_remove(at);
            #[cfg(verus_keep_ghost)]
            proof! {
                assert forall|other: Seq<char>| other != id@ implies (#[trigger] is_open(open@, other) <==> is_open(before, other)) by {
                    others_stay_open(before, at as int, open@, other);
                }
            }
        }
    }
    if opens {
        #[cfg(verus_keep_ghost)]
        proof_decl! { let ghost before = open@; }
        open.push(id.to_owned());
        #[cfg(verus_keep_ghost)]
        proof! {
            assert forall|other: Seq<char>| #[trigger] is_open(open@, other) <==> id@ == other || is_open(before, other) by {
                one_more_is_open(before, open@.last(), other);
            }
        }
    }
}
// Rule — A row opens or closes at most the one tool or the one approval that it names.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures work_after_rule(old(tools)@, old(approvals)@, change, final(tools)@, final(approvals)@)))]
pub fn work_after(tools: &mut Vec<String>, approvals: &mut Vec<String>, change: RowChange<'_>) {
    match change {
        RowChange::Keep => {}
        RowChange::Start(call) => open_after(tools, call, true),
        RowChange::Finish(call) => open_after(tools, call, false),
        RowChange::Ask(approval) => open_after(approvals, approval, true),
        RowChange::Answer(approval) => open_after(approvals, approval, false),
    }
}

// Rule — A turn is quiet since its last output only if every row up to the head was read, nothing holds it, no tool
// runs, no approval is open and the clock is not behind that output.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures progress_quiet_rule(state, head, open, now, result)))]
pub fn progress_quiet(
    state: ProgressState,
    head: u64,
    open: OpenWork,
    now: u64,
) -> Result<u64, ProgressHold> {
    if state.turn == state.next || head == u64::MAX || head + 1 != state.next {
        return Err(ProgressHold::HistoryUnavailable);
    }
    if let Some(hold) = state.hold {
        return Err(hold);
    }
    if open.tools != 0 {
        return Err(ProgressHold::ToolActive);
    }
    if open.approvals != 0 {
        return Err(ProgressHold::ApprovalPending);
    }
    if now < state.latest_at {
        return Err(ProgressHold::ClockMismatch);
    }
    Ok(now - state.latest_at)
}

// Rule — A running tool holds a turn only until its owner asks for a Stop. An open approval holds it in every case.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures holding_work_rule(open, stop_requested, holds)))]
pub fn holding_work(open: OpenWork, stop_requested: bool) -> OpenWork {
    OpenWork {
        tools: if stop_requested { 0 } else { open.tools },
        approvals: open.approvals,
    }
}

// Rule — Rows belong to a turn only when the Agent, the command and the number of the turn are the same.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_turn_rule(read, asked, same)))]
pub fn same_turn(read: TurnKey<'_>, asked: TurnKey<'_>) -> bool {
    read.agent == asked.agent && read.command == asked.command && read.turn == asked.turn
}

// Rule — A turn may be ended only on its own rows, read from its first one up to the head, when none of them ended it,
// left a gap or asked for an approval that is still open.
#[cfg_attr(verus_keep_ghost, verus_spec(settles => ensures history_settles_rule(read, state, open, asked, head, settles)))]
pub fn history_settles(
    read: TurnKey<'_>,
    state: ProgressState,
    open: OpenWork,
    asked: TurnKey<'_>,
    head: u64,
) -> bool {
    same_turn(read, asked)
        && state.turn == asked.turn
        && state.turn <= head
        && head < u64::MAX
        && state.next == head + 1
        && state.hold.is_none()
        && open.approvals == 0
}

// Rule — A page starts at the first row that was not read and ends at the head. After a page that brought no row, and
// after the head, there is no other page.
#[cfg_attr(verus_keep_ghost, verus_spec(page => ensures history_page_rule(before, next, head, page)))]
pub fn history_page(before: Option<i64>, next: u64, head: u64) -> Option<HistoryPage> {
    if next > head || head > i64::MAX as u64 {
        return None;
    }
    let first = next as i64;
    match before {
        Some(before) if before == first => None,
        _ => Some(HistoryPage {
            first,
            last: head as i64,
            limit: -(PAGE_ROWS as i64),
        }),
    }
}

// Rule — A check that read more than an ordinary one leaves out as many of the next rounds as it read in excess, so a
// turn never costs more for each round than an ordinary check.
#[cfg_attr(verus_keep_ghost, verus_spec(rounds => ensures check_rest_rule(read, ordinary, rounds)))]
pub fn check_rest(read: u32, ordinary: u32) -> u32 {
    if ordinary == 0 || read == 0 {
        0
    } else {
        (read - 1) / ordinary
    }
}

// Rule — A visit counts when its turn needed no check, when the check came to its end, or when it had the whole time of the
// sweep. A check that only got what earlier checks left over does not count.
#[cfg_attr(verus_keep_ghost, verus_spec(counts => ensures visit_counts_rule(first, visit, counts)))]
pub fn visit_counts(first: bool, visit: Visit) -> bool {
    first || !matches!(visit, Visit::CutShort)
}

// Rule — The next sweep starts with the first turn of this one whose visit does not count, and behind all of them when each
// one counts. So a sweep that visits any row moves on, and no turn is left out.
#[cfg_attr(verus_keep_ghost, verus_spec(behind => ensures left_behind_rule(visits@, behind)))]
pub fn left_behind(visits: &[Visit]) -> usize {
    let mut row = 0;
    let mut first = true;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            row <= visits.len(),
            first <==> no_check_before(visits@, row as int),
            forall|i: int| 0 <= i < row ==> #[trigger] has_counted(visits@, i),
        decreases visits.len() - row
    ))]
    while row < visits.len() {
        let visit = visits[row];
        if !visit_counts(first, visit) {
            return row;
        }
        first = first && matches!(visit, Visit::Passed);
        row += 1;
    }
    row
}

// Rule — Check readiness and the limit before the deadline. Only a selected, available and non-resting turn is checked.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures page_visit_rule(step, action)))]
pub fn page_visit(step: VisitStep<'_>) -> VisitAction {
    match step {
        VisitStep::RetainRest(ordering) => {
            if matches!(ordering, Ordering::Greater) {
                VisitAction::KeepRest
            } else {
                VisitAction::ExpireRest
            }
        }
        VisitStep::BeforeRow { ready, made, limit } => {
            if !ready || made == limit {
                VisitAction::Stop
            } else {
                VisitAction::ReadClock
            }
        }
        VisitStep::AtDeadline(ordering) => {
            if matches!(ordering, Ordering::Less) {
                VisitAction::Choose
            } else {
                VisitAction::Stop
            }
        }
        VisitStep::Choice(found) => {
            if found {
                VisitAction::ReadPlan
            } else {
                VisitAction::Pass
            }
        }
        VisitStep::Plan { available, resting } => {
            if !available || resting {
                VisitAction::MarkSeenAndPass
            } else {
                VisitAction::Check
            }
        }
        VisitStep::Checked(end) => match end {
            CheckEnd::Settled => VisitAction::Record {
                visit: Visit::Checked,
                evict: true,
            },
            CheckEnd::Open => VisitAction::Record {
                visit: Visit::Checked,
                evict: false,
            },
            CheckEnd::OutOfTime => VisitAction::Record {
                visit: Visit::CutShort,
                evict: false,
            },
        },
        VisitStep::Rest { counted, visited } => {
            if counted == visited {
                VisitAction::Rest
            } else {
                VisitAction::Keep
            }
        }
        VisitStep::EndPage(visits) => VisitAction::Advance(left_behind(visits)),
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
