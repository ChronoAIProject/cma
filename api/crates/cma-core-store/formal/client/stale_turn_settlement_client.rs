use cma_core_store::agent_log_codec::turn::LogEvent;
use cma_core_store::compared::rules::Compared;
use cma_core_store::stale_turns::settlement::rules::*;
use cma_core_store::workspaces::rules::StoredCell;
use vstd::prelude::*;

verus! {
    fn same(left: &u8, right: &u8) -> (same: bool)
        ensures same == (*left == *right),
    {
        *left == *right
    }

    pub fn another_instance_never_settles(own: &str, other: &str)
        requires other@ != own@,
    {
        let current = settlement_owner_is_current(SettlementOwner { coordinated: true, live: Some(true), instance: Some(own), token_instance: own });
        let expired = settlement_owner_is_current(SettlementOwner { coordinated: true, live: Some(false), instance: Some(own), token_instance: own });
        let later = settlement_owner_is_current(SettlementOwner { coordinated: true, live: None, instance: Some(own), token_instance: own });
        let moved = settlement_owner_is_current(SettlementOwner { coordinated: true, live: Some(true), instance: Some(other), token_instance: own });
        let unnamed = settlement_owner_is_current(SettlementOwner { coordinated: true, live: Some(true), instance: None, token_instance: own });
        let alone = settlement_owner_is_current(SettlementOwner { coordinated: false, live: Some(true), instance: Some(own), token_instance: own });
        assert(current && !moved && !unnamed && !expired && !later && !alone); // checks settlement_owner_rule as turn-settlement-owner with stale_turn_settlement_client::another_instance_never_settles in stale_turn_settlement::only_the_current_owner_settles
    }

    pub fn a_turn_is_settled_once() {
        let open = source_is_unsettled(SourceCommand { command: Compared { actual: &1u8, expected: &1u8, equal: same }, has_receipt: false, is_sealed: false });
        let changed = source_is_unsettled(SourceCommand { command: Compared { actual: &2u8, expected: &1u8, equal: same }, has_receipt: false, is_sealed: false });
        let settled = source_is_unsettled(SourceCommand { command: Compared { actual: &1u8, expected: &1u8, equal: same }, has_receipt: true, is_sealed: false });
        let sealed = source_is_unsettled(SourceCommand { command: Compared { actual: &1u8, expected: &1u8, equal: same }, has_receipt: false, is_sealed: true });
        assert(open && !changed && !settled && !sealed); // checks settlement_source_rule as turn-settlement-source with stale_turn_settlement_client::a_turn_is_settled_once in stale_turn_settlement::a_changed_record_ends_the_settlement
    }

    pub fn a_spent_budget_is_named_first() {
        let refused = apply_answer(ApplyFailure::Refused, Some(1));
        let aborted = apply_answer(ApplyFailure::Driver { transient: true }, None);
        let broken = apply_answer(ApplyFailure::Driver { transient: false }, Some(1));
        let spent = apply_answer(ApplyFailure::Refused, Some(0));
        let late = apply_answer(ApplyFailure::Driver { transient: true }, Some(0));
        assert(refused is Refusal && aborted is Conflict && broken is Unavailable && spent is SpentBudget && late is SpentBudget); // checks settlement_failure_rule as turn-settlement-failure with stale_turn_settlement_client::a_spent_budget_is_named_first in stale_turn_settlement::each_failure_keeps_its_answer
    }

    pub fn a_stop_moves_the_command_once(revision: u64)
        requires revision < u64::MAX,
    {
        let failed = settled_revision(revision, false);
        let stopped = settled_revision(revision, true);
        let last = settled_revision(u64::MAX, true);
        assert(failed == Some(revision) && stopped == Some((revision + 1) as u64) && last is None); // checks settlement_revision_rule as turn-settlement-revision with stale_turn_settlement_client::a_stop_moves_the_command_once in stale_turn_settlement::the_receipt_stands_on_the_settled_command
    }

    pub fn a_turn_has_a_bounded_length(turn: u64)
        requires turn < 1000,
    {
        let one = turn_length(turn, turn, 128);
        let most = turn_length(turn, turn + 127, 128);
        let more = turn_length(turn, turn + 128, 128);
        let none = turn_length(turn + 1, turn, 128);
        assert(one == Some(1u64) && most == Some(128u64) && more is None && none is None); // checks settlement_length_rule as turn-settlement-length with stale_turn_settlement_client::a_turn_has_a_bounded_length in stale_turn_settlement::an_open_approval_or_a_broken_history_holds_the_turn
    }

    pub fn an_ended_turn_is_never_settled(kind: &str)
        requires kind@ == "turn_completed"@ || kind@ == "conversation_gap"@,
    {
        proof {
            reveal_strlit("approval_requested"); reveal_strlit("approval_resolved"); reveal_strlit("turn_started");
            reveal_strlit("turn_completed"); reveal_strlit("conversation_gap"); reveal_strlit("agent_message");
            reveal_strlit("turn_failed"); reveal_strlit("turn_interrupted");
        }
        let started = approval_step("turn_started", 0);
        let absent = approval_step("agent_message", 0);
        let again = approval_step("turn_started", 1);
        let asked = approval_step("approval_requested", 1);
        let answered = approval_step("approval_resolved", 2);
        let ended = approval_step(kind, 3);
        assert(started is Keep && absent is Refuse && again is Refuse && asked is Open && answered is Close && ended is Refuse); // checks settlement_event_rule as turn-settlement-event with stale_turn_settlement_client::an_ended_turn_is_never_settled in stale_turn_settlement::an_open_approval_or_a_broken_history_holds_the_turn
    }

    pub fn an_earlier_or_a_later_open_approval_holds(one: &str, two: &str)
        requires one@ != two@,
    {
        let (ask, answer) = (ApprovalEvent { step: ApprovalStep::Open, approval: one }, ApprovalEvent { step: ApprovalStep::Close, approval: one });
        let (ask_two, answer_two) = (ApprovalEvent { step: ApprovalStep::Open, approval: two }, ApprovalEvent { step: ApprovalStep::Close, approval: two });
        let none: &[ApprovalEvent<'_>] = &[];
        let single: &[ApprovalEvent<'_>] = &[ask];
        let pair: &[ApprovalEvent<'_>] = &[ask, answer];
        let both: &[ApprovalEvent<'_>] = &[ask, ask_two, answer, answer_two];
        let first: &[ApprovalEvent<'_>] = &[ask, ask_two, answer_two];
        let last: &[ApprovalEvent<'_>] = &[answer, ask_two];
        let (empty, alone, closed) = (every_approval_is_answered(none), every_approval_is_answered(single), every_approval_is_answered(pair));
        let (all, leading, closing) = (every_approval_is_answered(both), every_approval_is_answered(first), every_approval_is_answered(last));
        assert(approval_answers(pair@[1], pair@[0]) && approval_answers(both@[2], both@[0]) && approval_answers(both@[3], both@[1]));
        assert(!approval_is_answered(single@[0], single, 0) && !approval_is_answered(first@[0], first, 0) && !approval_is_answered(last@[1], last, 1));
        assert(empty && !alone && closed && all && !leading && !closing); // checks settlement_approvals_rule as turn-settlement-approvals with stale_turn_settlement_client::an_earlier_or_a_later_open_approval_holds in stale_turn_settlement::an_open_approval_or_a_broken_history_holds_the_turn
    }

    pub fn the_first_end_of_the_turn_is_taken(turn: u64, other: u64)
        requires turn != other,
    {
        let none: &[LogEvent] = &[];
        let one: &[LogEvent] = &[LogEvent::TurnFailed(turn)];
        let foreign: &[LogEvent] = &[LogEvent::TurnFailed(other), LogEvent::TurnInterrupted(turn)];
        let last: &[LogEvent] = &[LogEvent::Other, LogEvent::TurnFailed(other), LogEvent::TurnFailed(turn)];
        let twice: &[LogEvent] = &[LogEvent::Other, LogEvent::TurnFailed(turn), LogEvent::TurnFailed(turn)];
        let (empty, single, refused) = (turn_end_position(none, turn, false), turn_end_position(one, turn, false), turn_end_position(foreign, turn, false));
        let (closing, first) = (turn_end_position(last, turn, false), turn_end_position(twice, turn, false));
        assert(settlement_terminal_rule(one@[0], turn, false, true) && settlement_terminal_rule(last@[2], turn, false, true) && settlement_terminal_rule(twice@[1], turn, false, true));
        assert(empty is None && single == Some(0usize) && refused is None && closing == Some(2usize) && first == Some(1usize)); // checks settlement_end_rule as turn-settlement-end with stale_turn_settlement_client::the_first_end_of_the_turn_is_taken in stale_turn_settlement::the_receipt_stands_on_the_settled_command
    }

    pub fn a_stopped_turn_ends_as_interrupted(turn: u64, other: u64)
        requires turn != other,
    {
        let failed = event_ends_turn(LogEvent::TurnFailed(turn), turn, false);
        let stopped = event_ends_turn(LogEvent::TurnInterrupted(turn), turn, true);
        let mixed = event_ends_turn(LogEvent::TurnFailed(turn), turn, true);
        let swapped = event_ends_turn(LogEvent::TurnInterrupted(turn), turn, false);
        let foreign = event_ends_turn(LogEvent::TurnFailed(other), turn, false);
        let completed = event_ends_turn(LogEvent::TurnCompleted(turn), turn, false);
        let deleted = event_ends_turn(LogEvent::Deleted, turn, true);
        assert(failed && stopped && !mixed && !swapped && !foreign && !completed && !deleted); // checks settlement_terminal_rule as turn-settlement-terminal with stale_turn_settlement_client::a_stopped_turn_ends_as_interrupted in stale_turn_settlement::the_receipt_stands_on_the_settled_command
    }

    pub fn a_receipt_of_another_proof_confirms_nothing(proof: &str, other: &str, key: &str, terminal: u64)
        requires proof@ != other@, key@ != other@, terminal < 1000,
    {
        let receipt = StoredReceipt { version: 1, proof, terminal: terminal as i64, budget_key: Some(key) };
        let same = receipt_is_of_this_proof(receipt, proof, terminal, key);
        let unpaid = receipt_is_of_this_proof(StoredReceipt { budget_key: None, ..receipt }, proof, terminal, key);
        let newer = receipt_is_of_this_proof(StoredReceipt { version: 2, ..receipt }, proof, terminal, key);
        let foreign = receipt_is_of_this_proof(StoredReceipt { proof: other, ..receipt }, proof, terminal, key);
        let later = receipt_is_of_this_proof(StoredReceipt { terminal: terminal as i64 + 1, ..receipt }, proof, terminal, key);
        let moved = receipt_is_of_this_proof(StoredReceipt { budget_key: Some(other), ..receipt }, proof, terminal, key);
        let negative = receipt_is_of_this_proof(StoredReceipt { terminal: -1, ..receipt }, proof, u64::MAX, key);
        assert(same && unpaid && !newer && !foreign && !later && !moved && !negative); // checks settlement_receipt_rule as turn-settlement-receipt with stale_turn_settlement_client::a_receipt_of_another_proof_confirms_nothing in stale_turn_settlement::a_receipt_counts_only_with_its_evidence
    }

    pub fn a_receipt_needs_its_event(agent: &str, other: &str, at: &str, terminal: u64)
        requires agent@ != other@, at@ != other@, terminal > 0,
    {
        let exact = event_confirms_receipt(StoredEvent { agent, sequence: terminal, kind: Compared { actual: &1u8, expected: &1u8, equal: same }, at }, agent, terminal, at);
        let foreign = event_confirms_receipt(StoredEvent { agent: other, sequence: terminal, kind: Compared { actual: &1u8, expected: &1u8, equal: same }, at }, agent, terminal, at);
        let earlier = event_confirms_receipt(StoredEvent { agent, sequence: terminal - 1, kind: Compared { actual: &1u8, expected: &1u8, equal: same }, at }, agent, terminal, at);
        let changed = event_confirms_receipt(StoredEvent { agent, sequence: terminal, kind: Compared { actual: &2u8, expected: &1u8, equal: same }, at }, agent, terminal, at);
        let moved = event_confirms_receipt(StoredEvent { agent, sequence: terminal, kind: Compared { actual: &1u8, expected: &1u8, equal: same }, at: other }, agent, terminal, at);
        assert(exact && !foreign && !earlier && !changed && !moved); // checks settlement_stored_event_rule as turn-settlement-stored-event with stale_turn_settlement_client::a_receipt_needs_its_event in stale_turn_settlement::a_receipt_counts_only_with_its_evidence
    }

    pub fn a_budget_row_needs_its_key(key: u64, row: u64) {
        let unused = budget_evidence(None::<u64>, None::<u64>);
        let both = budget_evidence(Some(key), Some(row));
        let lost = budget_evidence(Some(key), None::<u64>);
        let unnamed = budget_evidence(None::<u64>, Some(row));
        assert(unused is Unused && both == BudgetEvidence::Check(row) && lost is Contradiction && unnamed is Contradiction); // checks settlement_budget_rule as turn-settlement-budget with stale_turn_settlement_client::a_budget_row_needs_its_key in stale_turn_settlement::a_receipt_counts_only_with_its_evidence
    }

    pub fn each_term_reads_its_own_field(field: &'static str) {
        let id = term_path(SettlementTerm::Id);
        let version = term_path(SettlementTerm::Version);
        let revision = term_path(SettlementTerm::Revision);
        let absent = term_path(SettlementTerm::Absent(field));
        assert(id@ == "_id"@ && version@ == "document_schema_version"@ && revision@ == "revision"@ && absent@ == field@); // checks settlement_path_rule as turn-settlement-path with stale_turn_settlement_client::each_term_reads_its_own_field in stale_turn_settlement::each_row_is_selected_as_it_was_observed
    }

    /// The row that was observed. It also has a field that no term forbids, so not every list of terms selects it.
    pub open spec fn exact(read: spec_fn(SettlementTerm) -> int, kept: Seq<char>) -> StoredRow {
        StoredRow { cell: |term: SettlementTerm| StoredCell::One(read(term)), fields: Set::empty().insert(kept) }
    }

    /// The same row with another value in one field.
    pub open spec fn changed(read: spec_fn(SettlementTerm) -> int, kept: Seq<char>, field: SettlementTerm, other: int) -> StoredRow {
        StoredRow {
            cell: |term: SettlementTerm| if term == field { StoredCell::One(other) } else { StoredCell::One(read(term)) },
            ..exact(read, kept)
        }
    }

    /// The same row with one more field.
    pub open spec fn marked(read: spec_fn(SettlementTerm) -> int, kept: Seq<char>, field: Seq<char>) -> StoredRow {
        StoredRow { fields: Set::empty().insert(kept).insert(field), ..exact(read, kept) }
    }

    pub fn a_changed_parent_is_not_fenced(read: Ghost<spec_fn(SettlementTerm) -> int>, other: Ghost<int>, kept: &str)
        requires other@ != read@(SettlementTerm::Id), other@ != read@(SettlementTerm::Version), other@ != read@(SettlementTerm::Revision),
    {
        let terms = parent_fence_terms();
        assert(parent_selected(terms, exact(read@, kept@), read@) && !parent_selected(terms, changed(read@, kept@, SettlementTerm::Id, other@), read@) && !parent_selected(terms, changed(read@, kept@, SettlementTerm::Version, other@), read@) && !parent_selected(terms, changed(read@, kept@, SettlementTerm::Revision, other@), read@)); // checks settlement_parent_rule as turn-settlement-parent with stale_turn_settlement_client::a_changed_parent_is_not_fenced in stale_turn_settlement::each_row_is_selected_as_it_was_observed
    }

    pub fn a_command_takes_one_receipt(read: Ghost<spec_fn(SettlementTerm) -> int>, other: Ghost<int>, kept: &str)
        requires kept@ != "stale_turn_publication"@, kept@ != "channel_history_seal"@,
            other@ != read@(SettlementTerm::Id), other@ != read@(SettlementTerm::Revision),
    {
        let terms = command_receipt_terms();
        assert(command_selected(terms, exact(read@, kept@), read@) && !command_selected(terms, changed(read@, kept@, SettlementTerm::Id, other@), read@) && !command_selected(terms, changed(read@, kept@, SettlementTerm::Revision, other@), read@) && !command_selected(terms, marked(read@, kept@, "stale_turn_publication"@), read@) && !command_selected(terms, marked(read@, kept@, "channel_history_seal"@), read@)); // checks settlement_command_rule as turn-settlement-command with stale_turn_settlement_client::a_command_takes_one_receipt in stale_turn_settlement::each_row_is_selected_as_it_was_observed
    }
}
