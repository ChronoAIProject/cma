use crate::compared::rules::{agree, one_answer};
use crate::workspaces::rules::{cell_matches, StoredCell};
verus! {

pub open spec fn settlement_owner_rule(owner: SettlementOwner<'_>, current: bool) -> bool {
    current <==> {
        &&& owner.coordinated
        &&& owner.live == Some(true)
        &&& owner.instance is Some
        &&& owner.instance->0@ == owner.token_instance@
    }
}

#[verifier::prophetic]
pub open spec fn settlement_source_rule<'a, D, E: Fn(&'a D, &'a D) -> bool>(source: SourceCommand<'a, D, E>, open: bool) -> bool {
    open <==> agree(source.command) && !(source.has_receipt || source.is_sealed)
}

pub open spec fn settlement_failure_rule(failure: ApplyFailure, remaining: Option<i64>, answer: ApplyAnswer) -> bool {
    &&& (answer is SpentBudget <==> remaining == Some(0i64))
    &&& (remaining != Some(0i64) ==> match failure {
        ApplyFailure::Refused => answer is Refusal,
        ApplyFailure::Driver { transient } => if transient { answer is Conflict } else { answer is Unavailable },
    })
}

pub open spec fn settlement_revision_rule(revision: u64, interrupted: bool, settled: Option<u64>) -> bool {
    let next = revision + if interrupted { 1int } else { 0int };
    &&& (settled is None <==> next > u64::MAX)
    &&& (settled is Some ==> settled->0 == next)
}

pub open spec fn settlement_length_rule(turn: u64, head: u64, limit: u64, length: Option<u64>) -> bool {
    let events = head - turn + 1;
    &&& (length is Some <==> 1 <= events <= limit)
    &&& (length is Some ==> length->0 == events)
}

/// The events that begin or end a turn, or break the history.
pub open spec fn is_turn_border(kind: Seq<char>) -> bool {
    ||| kind == "turn_started"@
    ||| kind == "turn_completed"@
    ||| kind == "turn_failed"@
    ||| kind == "turn_interrupted"@
    ||| kind == "conversation_gap"@
}

pub open spec fn settlement_event_rule(kind: &str, offset: usize, step: ApprovalStep) -> bool {
    if offset == 0 {
        (step is Keep <==> kind@ == "turn_started"@) && (step is Refuse <==> kind@ != "turn_started"@)
    } else {
        &&& (kind@ == "approval_requested"@ ==> step is Open)
        &&& (step is Open ==> kind@ == "approval_requested"@)
        &&& (step is Close <==> kind@ == "approval_resolved"@ && kind@ != "approval_requested"@)
        &&& (step is Refuse <==> is_turn_border(kind@) && kind@ != "approval_requested"@ && kind@ != "approval_resolved"@)
    }
}

pub open spec fn settlement_terminal_rule(event: LogEvent, turn: u64, interrupted: bool, ends: bool) -> bool {
    ends <==> event == if interrupted { LogEvent::TurnInterrupted(turn) } else { LogEvent::TurnFailed(turn) }
}

/// A later event answers this request.
pub open spec fn approval_answers(later: ApprovalEvent<'_>, request: ApprovalEvent<'_>) -> bool {
    later.step is Close && later.approval@ == request.approval@
}

/// The event at this place is no request, or a later event answers it.
pub open spec fn approval_is_answered(event: ApprovalEvent<'_>, events: &[ApprovalEvent<'_>], at: int) -> bool {
    event.step is Open ==> exists |j: int| at < j < events@.len() && approval_answers(#[trigger] events@[j], event)
}

pub open spec fn settlement_approvals_rule(events: &[ApprovalEvent<'_>], answered: bool) -> bool {
    answered <==> forall |i: int| 0 <= i < events@.len() ==> approval_is_answered(#[trigger] events@[i], events, i)
}

pub open spec fn settlement_end_rule(events: &[LogEvent], turn: u64, interrupted: bool, at: Option<usize>) -> bool {
    match at {
        None => forall |i: int| 0 <= i < events@.len() ==> settlement_terminal_rule(#[trigger] events@[i], turn, interrupted, false),
        Some(place) => place < events@.len() && settlement_terminal_rule(events@[place as int], turn, interrupted, true)
            && forall |i: int| 0 <= i < place ==> settlement_terminal_rule(#[trigger] events@[i], turn, interrupted, false),
    }
}

pub open spec fn settlement_receipt_rule(receipt: StoredReceipt<'_>, proof: &str, terminal: u64, key: &str, same: bool) -> bool {
    same <==> {
        &&& receipt.version == 1
        &&& receipt.proof@ == proof@
        &&& receipt.terminal as int == terminal as int
        &&& (receipt.budget_key is Some ==> receipt.budget_key->0@ == key@)
    }
}

#[verifier::prophetic]
pub open spec fn settlement_stored_event_rule<'a, K, E: Fn(&'a K, &'a K) -> bool>(event: StoredEvent<'a, K, E>, agent: &str, terminal: u64, at: &str, confirms: bool) -> bool {
    confirms <==> {
        &&& event.agent@ == agent@
        &&& event.sequence == terminal
        &&& agree(event.kind)
        &&& event.at@ == at@
    }
}

pub open spec fn settlement_budget_rule<K, R>(recorded: Option<K>, row: Option<R>, evidence: BudgetEvidence<R>) -> bool {
    &&& (evidence is Unused <==> recorded is None && row is None)
    &&& (recorded is Some && row is Some ==> evidence == BudgetEvidence::Check(row->0))
    &&& (evidence is Contradiction <==> recorded is Some != row is Some)
}

pub open spec fn settlement_path_rule(term: SettlementTerm, path: &str) -> bool {
    path@ == match term {
        SettlementTerm::Id => "_id"@,
        SettlementTerm::Version => "document_schema_version"@,
        SettlementTerm::Revision => "revision"@,
        SettlementTerm::Absent(field) => field@,
    }
}

/// A stored row as an equality query sees it. `fields` has every path that exists.
pub struct StoredRow {
    pub cell: spec_fn(SettlementTerm) -> StoredCell,
    pub fields: Set<Seq<char>>,
}

pub open spec fn settlement_term_holds(term: SettlementTerm, row: StoredRow, read: spec_fn(SettlementTerm) -> int) -> bool {
    match term {
        SettlementTerm::Absent(field) => !row.fields.contains(field@),
        _ => cell_matches((row.cell)(term), read(term)),
    }
}

/// What the query with these three terms answers for a stored Sandbox.
pub open spec fn parent_selected(terms: [SettlementTerm; 3], row: StoredRow, read: spec_fn(SettlementTerm) -> int) -> bool {
    &&& settlement_term_holds(terms@[0], row, read)
    &&& settlement_term_holds(terms@[1], row, read)
    &&& settlement_term_holds(terms@[2], row, read)
}

pub open spec fn settlement_parent_rule(terms: [SettlementTerm; 3]) -> bool {
    forall |row: StoredRow, read: spec_fn(SettlementTerm) -> int|
        #[trigger] parent_selected(terms, row, read) <==> {
            &&& cell_matches((row.cell)(SettlementTerm::Id), read(SettlementTerm::Id))
            &&& cell_matches((row.cell)(SettlementTerm::Version), read(SettlementTerm::Version))
            &&& cell_matches((row.cell)(SettlementTerm::Revision), read(SettlementTerm::Revision))
        }
}

/// What the query with these four terms answers for a stored command.
pub open spec fn command_selected(terms: [SettlementTerm; 4], row: StoredRow, read: spec_fn(SettlementTerm) -> int) -> bool {
    &&& settlement_term_holds(terms@[0], row, read)
    &&& settlement_term_holds(terms@[1], row, read)
    &&& settlement_term_holds(terms@[2], row, read)
    &&& settlement_term_holds(terms@[3], row, read)
}

pub open spec fn settlement_command_rule(terms: [SettlementTerm; 4]) -> bool {
    forall |row: StoredRow, read: spec_fn(SettlementTerm) -> int|
        #[trigger] command_selected(terms, row, read) <==> {
            &&& cell_matches((row.cell)(SettlementTerm::Id), read(SettlementTerm::Id))
            &&& cell_matches((row.cell)(SettlementTerm::Revision), read(SettlementTerm::Revision))
            &&& !row.fields.contains("stale_turn_publication"@)
            &&& !row.fields.contains("channel_history_seal"@)
        }
}
}
