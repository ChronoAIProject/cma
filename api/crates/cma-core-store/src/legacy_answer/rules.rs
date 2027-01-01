#[allow(unused_imports, reason = "Verus omits the Serde derives")]
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AnswerScope<'a> {
    pub incarnation: &'a str,
    pub owner: &'a str,
    pub worktree: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub head: u64,
}

// Rule — A fresh Agent must retain the original answer authority and cover the captured head.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures legacy_answer_scope_rule(expected, current, accepted)))]
pub fn answer_scope_matches(expected: AnswerScope<'_>, current: AnswerScope<'_>) -> bool {
    expected.incarnation == current.incarnation
        && expected.owner == current.owner
        && expected.worktree == current.worktree
        && expected.workspace == current.workspace
        && expected.sandbox == current.sandbox
        && current.head >= expected.head
}

// Rule — A legacy answer may be prepared or read only strictly before head and past the first row.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures legacy_answer_window_rule(sequence, head, accepted)))]
pub fn answer_in_window(sequence: i128, head: i128) -> bool {
    sequence >= 2 && sequence < head
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WitnessFacts<'a> {
    pub sequence: i64,
    pub digest: &'a [u8],
}

// Rule — A retained witness has a positive row and exactly 64 ASCII hexadecimal digits.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures legacy_answer_witness_rule(witness, valid)))]
pub fn valid_witness(witness: WitnessFacts<'_>) -> bool {
    let digest = witness.digest;
    if witness.sequence <= 0 || digest.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            digest@ == witness.digest@,
            witness.sequence > 0,
            digest.len() == 64,
            index <= digest.len(),
            forall|i: int| 0 <= i < index ==> witness_hex(#[trigger] digest@[i]),
        decreases digest.len() - index
    ))]
    while index < digest.len() {
        let byte = digest[index];
        if !((b'0' <= byte && byte <= b'9')
            || (b'a' <= byte && byte <= b'f')
            || (b'A' <= byte && byte <= b'F'))
        {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Replay compares the original sequence and the full case-sensitive digest.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures legacy_answer_replay_rule(stored, observed, matched)))]
pub fn witness_matches(stored: WitnessFacts<'_>, observed: WitnessFacts<'_>) -> bool {
    if stored.sequence != observed.sequence || stored.digest.len() != observed.digest.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            stored.sequence == observed.sequence,
            index <= stored.digest.len(),
            stored.digest.len() == observed.digest.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] stored.digest@[i]) == observed.digest@[i],
        decreases stored.digest.len() - index
    ))]
    while index < stored.digest.len() {
        if stored.digest[index] != observed.digest[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PhaseFacts<'a> {
    Prefix {
        before: i64,
    },
    Suffix {
        start: WitnessFacts<'a>,
        after: i64,
    },
    Ready {
        start: WitnessFacts<'a>,
        end: WitnessFacts<'a>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProofFacts<'a> {
    pub key: &'a str,
    pub owner: &'a str,
    pub answer: WitnessFacts<'a>,
    pub phase: PhaseFacts<'a>,
}

// Rule — Permit only the exact owner, key, answer and retained phase coordinates.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures legacy_answer_stored_proof_rule(proof, key, owner, sequence, head, accepted)))]
pub fn retained_proof_matches(
    proof: ProofFacts<'_>,
    key: &str,
    owner: &str,
    sequence: i64,
    head: i64,
) -> bool {
    let phase_valid = match proof.phase {
        PhaseFacts::Prefix { before } => 2 <= before && before <= sequence,
        PhaseFacts::Suffix { start, after } => {
            valid_witness(start) && start.sequence < sequence && sequence <= after && after <= head
        }
        PhaseFacts::Ready { start, end } => {
            valid_witness(start)
                && start.sequence < sequence
                && valid_witness(end)
                && end.sequence > sequence
                && end.sequence <= head
        }
    };
    proof.key == key
        && proof.owner == owner
        && proof.answer.sequence == sequence
        && valid_witness(proof.answer)
        && phase_valid
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PAGE_BYTES: usize = 4 * 1024 * 1024;

// Rule — Permit one oversized first row and stop before decoding any later row over budget.
#[cfg_attr(verus_keep_ghost, verus_spec(charge => ensures legacy_answer_page_charge_rule(bytes, size, charge)))]
pub fn charge_page_row(bytes: usize, size: usize) -> Option<usize> {
    let total = bytes.saturating_add(size);
    if bytes > 0 && total > PAGE_BYTES {
        None
    } else {
        Some(total)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanPosition<W> {
    Prefix(i64),
    Suffix { start: W, after: i64 },
    Ready,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanPlan<W> {
    Prefix {
        before: i64,
        expected: i64,
    },
    Suffix {
        start: W,
        after: i64,
        through: i64,
        expected: i64,
    },
    Refuse,
}

// Rule — A prefix descends from its exclusive bound. A suffix ascends to the captured head.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures legacy_answer_scan_plan_rule(position, head, plan)))]
pub fn scan_plan<W>(position: ScanPosition<W>, head: i64) -> ScanPlan<W> {
    match position {
        ScanPosition::Prefix(before) if before >= 2 => ScanPlan::Prefix {
            before,
            expected: before - 1,
        },
        ScanPosition::Suffix { start, after } if after < head => ScanPlan::Suffix {
            start,
            after,
            through: head,
            expected: after + 1,
        },
        _ => ScanPlan::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanDirection {
    Descending,
    Ascending,
}

// Rule — Read a positive row at or before the captured head.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures legacy_answer_scan_row_rule(expected, head, eligible)))]
pub fn scan_row_in_range(expected: i64, head: i64) -> bool {
    expected > 0 && expected <= head
}

// Rule — Read only a positive in-range row; advancing past the ascending head refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures legacy_answer_scan_advance_rule(expected, head, direction, next)))]
pub fn scan_advance(expected: i64, head: i64, direction: ScanDirection) -> Option<i64> {
    if !scan_row_in_range(expected, head) {
        return None;
    }
    match direction {
        ScanDirection::Descending => Some(expected - 1),
        ScanDirection::Ascending if expected < head => Some(expected + 1),
        ScanDirection::Ascending => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparationGuard<'a> {
    pub agent: &'a str,
    pub revision: i64,
    pub head: i64,
    pub schema: i64,
    pub quarantine_exists: bool,
}

// Rule — Pin the original Agent, revision and head on an unquarantined legacy row.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures legacy_answer_write_guard_rule(agent, revision, head, guard)))]
pub fn preparation_guard(agent: &str, revision: i64, head: i64) -> PreparationGuard<'_> {
    PreparationGuard {
        agent,
        revision,
        head,
        schema: 1,
        quarantine_exists: false,
    }
}

// Rule — Exactly one matched aggregate authorizes preparing another proof page.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures legacy_answer_write_match_rule(matched, accepted)))]
pub fn preparation_matched(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PointQuery<'a> {
    pub agent_field: &'static str,
    pub sequence_field: &'static str,
    pub hint: &'static str,
    pub agent: &'a str,
    pub sequence: i64,
    pub snapshot: bool,
}

// Rule — Read the exact requested sequence for the original Agent with the point index.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures legacy_answer_point_query_rule(agent, sequence, snapshot, plan)))]
pub fn point_query(agent: &str, sequence: i64, snapshot: bool) -> PointQuery<'_> {
    PointQuery {
        agent_field: "agent_id",
        sequence_field: "seq",
        hint: "agent_log_sequence",
        agent,
        sequence,
        snapshot,
    }
}

// Rule — Only the requested Agent and source sequence may supply evidence for a legacy answer.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures legacy_answer_point_lineage_rule(requested_agent, requested_seq, stored_agent, stored_seq, accepted)))]
pub fn point_lineage(
    requested_agent: &str,
    requested_seq: i64,
    stored_agent: &str,
    stored_seq: i64,
) -> bool {
    requested_seq == stored_seq && requested_agent == stored_agent
}

// Rule — A point supplies evidence only for its own Agent and sequence, with a decoded UTC timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures legacy_answer_point_evidence_rule(requested_agent, requested_seq, stored_agent, stored_seq, utc, accepted)
))]
pub fn point_evidence(
    requested_agent: &str,
    requested_seq: i64,
    stored_agent: &str,
    stored_seq: i64,
    utc: Option<u64>,
) -> bool {
    point_lineage(requested_agent, requested_seq, stored_agent, stored_seq) && utc.is_some()
}

// Rule — Preserve the exact unsigned coordinate if MongoDB can store it as a signed integer.
#[cfg_attr(verus_keep_ghost, verus_spec(signed => ensures legacy_answer_coordinate_rule(value, signed)))]
pub fn signed_coordinate(value: u64) -> Option<i64> {
    if value > i64::MAX as u64 {
        None
    } else {
        Some(value as i64)
    }
}

// Rule — A Ready receipt can be read only when its terminal row is inside the captured head.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures legacy_answer_ready_bound_rule(end, head, accepted)))]
pub fn ready_bound(end: i64, head: i64) -> bool {
    end <= head
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct Witness {
    pub seq: i64,
    pub digest: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum Phase<W> {
    Prefix { before: i64 },
    Suffix { start: W, after: i64 },
    Ready { start: W, end: W },
}

// Rule — A ready record directs the caller to its original endpoints and reports ready.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_answer_preparation_dispatch_rule(phase, result)))]
pub fn preparation_dispatch<W>(phase: &Phase<W>) -> (Option<(&W, &W)>, &'static str) {
    match phase {
        Phase::Ready { start, end } => (Some((start, end)), preparation_status(true)),
        Phase::Prefix { .. } | Phase::Suffix { .. } => (None, preparation_status(false)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ScanQuery<'a> {
    pub verify_start: Option<&'a Witness>,
    pub first_field: &'static str,
    pub first_bound: i64,
    pub second_field: &'static str,
    pub second_bound: i64,
    pub expected: i64,
    pub order: i32,
    pub direction: ScanDirection,
}

// Rule — The retained phase fixes the signed query bounds, direction and start-witness read.
#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures legacy_answer_scan_query_rule(phase, head, query)))]
pub fn scan_query(phase: &Phase<Witness>, head: i64) -> Option<ScanQuery<'_>> {
    let position = match phase {
        Phase::Prefix { before } => ScanPosition::Prefix(*before),
        Phase::Suffix { start, after } => ScanPosition::Suffix {
            start,
            after: *after,
        },
        Phase::Ready { .. } => ScanPosition::Ready,
    };
    match scan_plan(position, head) {
        ScanPlan::Prefix { before, expected } => Some(ScanQuery {
            verify_start: None,
            first_field: "$lt",
            first_bound: before,
            second_field: "$gt",
            second_bound: 0,
            expected,
            order: -1,
            direction: ScanDirection::Descending,
        }),
        ScanPlan::Suffix {
            start,
            after,
            through,
            expected,
        } => Some(ScanQuery {
            verify_start: Some(start),
            first_field: "$gt",
            first_bound: after,
            second_field: "$lte",
            second_bound: through,
            expected,
            order: 1,
            direction: ScanDirection::Ascending,
        }),
        ScanPlan::Refuse => None,
    }
}

// Rule — Return the public preparation state of the saved proof.
#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures legacy_answer_preparation_status_rule(ready, status)))]
pub fn preparation_status(ready: bool) -> &'static str {
    if ready {
        "ready"
    } else {
        "preparing"
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnswerEvent {
    TurnStarted(u64),
    TurnCompleted(u64),
    Message,
    Boundary,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnswerScan {
    Prefix,
    Suffix { turn: u64 },
    Ready,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanAction {
    FoundStart,
    FoundEnd,
    Continue,
    Refuse,
    Corrupt,
}

// Rule — Recognize the exact start and terminal rows before applying any boundary refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures legacy_answer_scan_action_rule(scan, sequence, event, action)))]
pub fn scan_action(scan: AnswerScan, sequence: u64, event: AnswerEvent) -> ScanAction {
    match (scan, event) {
        (AnswerScan::Ready, _) => ScanAction::Corrupt,
        (AnswerScan::Prefix, AnswerEvent::TurnStarted(turn)) if turn == sequence => {
            ScanAction::FoundStart
        }
        (AnswerScan::Suffix { turn }, AnswerEvent::TurnCompleted(completed))
            if completed == turn =>
        {
            ScanAction::FoundEnd
        }
        (AnswerScan::Prefix, AnswerEvent::Message) => ScanAction::Continue,
        (AnswerScan::Prefix, AnswerEvent::Other) => ScanAction::Continue,
        (AnswerScan::Suffix { .. }, AnswerEvent::Other) => ScanAction::Continue,
        _ => ScanAction::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PhaseStep {
    ReadStart { after: i64 },
    ReadEnd { start: Witness },
    Continue(Phase<Witness>),
    Refuse,
    Corrupt,
}

// Rule — The retained phase and observed row determine the next witness read or exact cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures legacy_answer_scan_transition_rule(phase, expected, row, event, answer, step)))]
pub fn scan_transition(
    phase: Phase<Witness>,
    expected: i64,
    row: u64,
    event: AnswerEvent,
    answer: i64,
) -> PhaseStep {
    match phase {
        Phase::Prefix { .. } => match scan_action(AnswerScan::Prefix, row, event) {
            ScanAction::FoundStart => PhaseStep::ReadStart { after: answer },
            ScanAction::Continue => PhaseStep::Continue(Phase::Prefix { before: expected }),
            _ => PhaseStep::Refuse,
        },
        Phase::Suffix { start, .. } => {
            let turn = start.seq as u64;
            match scan_action(AnswerScan::Suffix { turn }, row, event) {
                ScanAction::FoundEnd => PhaseStep::ReadEnd { start },
                ScanAction::Continue => PhaseStep::Continue(Phase::Suffix {
                    start,
                    after: expected,
                }),
                _ => PhaseStep::Refuse,
            }
        }
        Phase::Ready { .. } => PhaseStep::Corrupt,
    }
}

// Rule — The endpoint declarations must identify one completed turn.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures legacy_answer_endpoints_rule(start, first, last, valid)))]
pub fn endpoints_match(start: u64, first: AnswerEvent, last: AnswerEvent) -> bool {
    matches!(first, AnswerEvent::TurnStarted(sequence) if sequence == start)
        && matches!(last, AnswerEvent::TurnCompleted(sequence) if sequence == start)
}

// Rule — Return the original message only if it has at least one non-whitespace scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_answer_content_rule(message, result)))]
pub fn nonblank_message(message: Option<&str>) -> Option<&str> {
    let Some(content) = message else {
        return None;
    };
    let has_text = content.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == !character.is_whitespace()))]
        |character: char| !character.is_whitespace(),
    );
    if has_text {
        Some(content)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CurrentRow<R> {
    Missing,
    Quarantined,
    CheckFormat(R),
}

// Rule — Refuse a quarantined row before reading its format.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures legacy_answer_current_row_rule(row, plan)))]
pub fn current_row<R>(row: Option<(R, bool)>) -> CurrentRow<R> {
    match row {
        None => CurrentRow::Missing,
        Some((_, true)) => CurrentRow::Quarantined,
        Some((row, false)) => CurrentRow::CheckFormat(row),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CurrentFormat<E> {
    Decode,
    Advanced,
    Invalid(E),
}

// Rule — Only the confirmed legacy format permits decoding the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures legacy_answer_current_format_rule(observed, plan)))]
pub fn current_format<F, E>(observed: Result<Option<F>, E>) -> CurrentFormat<E> {
    match observed {
        Ok(None) => CurrentFormat::Decode,
        Ok(Some(_)) => CurrentFormat::Advanced,
        Err(error) => CurrentFormat::Invalid(error),
    }
}

// Rule — The original start, requested answer, and terminal coordinates are read in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(points => ensures legacy_answer_receipt_points_rule(start, answer, terminal, points)))]
pub fn receipt_points(start: i64, answer: i64, terminal: i64) -> [i64; 3] {
    [start, answer, terminal]
}

// formal: core — Read the start, the answer and the terminal point in the proved order on one owned session. | legacy_answer::rules::receipt_points
pub async fn read_receipt_points<S, R, E, F>(
    session: S,
    start: i64,
    answer: i64,
    terminal: i64,
    mut read: impl FnMut(S, i64) -> F,
) -> Result<(S, [R; 3]), E>
where
    F: std::future::Future<Output = Result<(S, R), E>>,
{
    let [start, answer, terminal] = receipt_points(start, answer, terminal);
    let (session, start) = read(session, start).await?;
    let (session, answer) = read(session, answer).await?;
    let (session, terminal) = read(session, terminal).await?;
    Ok((session, [start, answer, terminal]))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AccountReadiness<E> {
    Proceed,
    Erasing,
    Unavailable(E),
}

// Rule — Only an affirmative observation that no erasure is underway permits more work.
#[cfg_attr(verus_keep_ghost, verus_spec(gate => ensures legacy_answer_account_gate_rule(observed, gate)))]
pub fn account_gate<E>(observed: Result<bool, E>) -> AccountReadiness<E> {
    match observed {
        Ok(false) => AccountReadiness::Proceed,
        Ok(true) => AccountReadiness::Erasing,
        Err(error) => AccountReadiness::Unavailable(error),
    }
}

// Rule — A legacy proof key uses the exact original incarnation and signed sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(parts => ensures legacy_answer_key_parts_rule(incarnation, sequence, parts)))]
pub fn legacy_answer_key_parts(incarnation: &str, sequence: i64) -> (&str, i64) {
    (incarnation, sequence)
}
