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

pub open spec fn settlement_failure_rule(failure: ApplyFailure, answer: ApplyAnswer) -> bool {
    match failure {
        ApplyFailure::Refused => answer is Refusal,
        ApplyFailure::Driver { transient } => if transient { answer is Conflict } else { answer is Unavailable },
    }
}

pub open spec fn settlement_revision_rule(revision: u64, interrupted: bool, settled: Option<u64>) -> bool {
    let next = revision + if interrupted { 1int } else { 0int };
    &&& (settled is None <==> next > u64::MAX)
    &&& (settled is Some ==> settled->0 == next)
}

pub open spec fn settlement_terminal_rule(event: LogEvent, turn: u64, interrupted: bool, ends: bool) -> bool {
    ends <==> event == if interrupted { LogEvent::TurnInterrupted(turn) } else { LogEvent::TurnFailed(turn) }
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

pub open spec fn apply_stale_turn_rule(step: SettlementStep, action: SettlementAction) -> bool {
    match step {
        SettlementStep::ActiveTurn(turn) => match turn {
            Some(turn) => action matches SettlementAction::LocateTerminal(exact) && exact == turn,
            None => action is Conflict,
        },
        SettlementStep::Terminal(found) => if found { action is ReadHistory } else { action is Conflict },
        SettlementStep::History(found) => if found { action is ReadSource } else { action is Conflict },
        SettlementStep::SourceRow(found) => if found { action is DecodeSource } else { action is Conflict },
        SettlementStep::SourceUnsettled(found) => if found { action is ReadParent } else { action is Conflict },
        SettlementStep::ParentRow(found) => if found { action is DecodeParent } else { action is Conflict },
        SettlementStep::ParentMatches(found) => if found { action is FenceParent } else { action is Conflict },
        SettlementStep::ParentFence(matched) => if matched == 1 { action is CheckStop } else { action is Conflict },
        SettlementStep::StopRequested(found) => if found { action is ReadStop } else { action is ReadControls },
        SettlementStep::StopRow(found) => if found { action is CheckStopIdentity } else { action is Conflict },
        SettlementStep::StopMatches(found) => if found { action is ReadControls } else { action is Conflict },
        SettlementStep::PendingControls(found) => if found { action is Conflict } else { action is ReadAgent },
        SettlementStep::AgentRow(found) => if found { action is DecodeAgent } else { action is Conflict },
        SettlementStep::AgentMatches(found) => if found { action is CheckCheckpoint } else { action is Conflict },
        SettlementStep::CheckpointMatches(found) => if found { action is ReadLastLog } else { action is Conflict },
        SettlementStep::LastLogRow(found) => if found { action is ReadBudget } else { action is Conflict },
        SettlementStep::OriginalBudget(found) => if found { action is ValidateOriginalBudget } else { action is Publish },
        SettlementStep::Published(found) => if found { action is ReadSettledBudget } else { action is EncodeReceipt },
        SettlementStep::SettledBudgetRow(found) => if found { action is ValidateSettledBudget } else { action is Conflict },
        SettlementStep::ReceiptRevision(revision) => if revision is Some { action matches SettlementAction::WriteReceipt(actual) && actual == revision->Some_0 } else { action is Conflict },
        SettlementStep::ReceiptWrite(matched) => if matched == 1 { action is Complete } else { action is Conflict },
    }
}

}
