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

    pub fn a_failure_keeps_its_answer() {
        let refused = apply_answer(ApplyFailure::Refused);
        let aborted = apply_answer(ApplyFailure::Driver { transient: true });
        let broken = apply_answer(ApplyFailure::Driver { transient: false });
        assert(refused is Refusal && aborted is Conflict && broken is Unavailable); // checks settlement_failure_rule as turn-settlement-failure with stale_turn_settlement_client::a_failure_keeps_its_answer in stale_turn_settlement::each_failure_keeps_its_answer
    }

    pub fn a_stop_moves_the_command_once(revision: u64)
        requires revision < u64::MAX,
    {
        let failed = settled_revision(revision, false);
        let stopped = settled_revision(revision, true);
        let last = settled_revision(u64::MAX, true);
        assert(failed == Some(revision) && stopped == Some((revision + 1) as u64) && last is None); // checks settlement_revision_rule as turn-settlement-revision with stale_turn_settlement_client::a_stop_moves_the_command_once in stale_turn_settlement::the_receipt_stands_on_the_settled_command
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
    fn settlement_steps() {
        let absent = apply_stale_turn(SettlementStep::ActiveTurn(None));
        let found = apply_stale_turn(SettlementStep::ActiveTurn(Some(11)));
        assert(absent is Conflict && (found matches SettlementAction::LocateTerminal(exact) && exact == 11)); // checks apply_stale_turn_rule as apply_stale_turn_active_turn with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::only_two_events_end_a_stale_turn definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_terminal = apply_stale_turn(SettlementStep::Terminal(false));
        let advance_terminal = apply_stale_turn(SettlementStep::Terminal(true));
        assert(refuse_terminal is Conflict && advance_terminal is ReadHistory); // checks apply_stale_turn_rule with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::only_two_events_end_a_stale_turn
        let refuse_history = apply_stale_turn(SettlementStep::History(false));
        let advance_history = apply_stale_turn(SettlementStep::History(true));
        assert(refuse_history is Conflict && advance_history is ReadSource); // checks apply_stale_turn_rule as apply_stale_turn_history with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::an_open_approval_or_a_broken_history_holds_the_turn definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_source_row = apply_stale_turn(SettlementStep::SourceRow(false));
        let advance_source_row = apply_stale_turn(SettlementStep::SourceRow(true));
        assert(refuse_source_row is Conflict && advance_source_row is DecodeSource); // checks apply_stale_turn_rule as apply_stale_turn_source_row with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_changed_record_ends_the_settlement definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_source_unsettled = apply_stale_turn(SettlementStep::SourceUnsettled(false));
        let advance_source_unsettled = apply_stale_turn(SettlementStep::SourceUnsettled(true));
        assert(refuse_source_unsettled is Conflict && advance_source_unsettled is ReadParent); // checks apply_stale_turn_rule as apply_stale_turn_source_unsettled with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_changed_record_ends_the_settlement definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_parent_row = apply_stale_turn(SettlementStep::ParentRow(false));
        let advance_parent_row = apply_stale_turn(SettlementStep::ParentRow(true));
        assert(refuse_parent_row is Conflict && advance_parent_row is DecodeParent); // checks apply_stale_turn_rule as apply_stale_turn_parent_row with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_changed_record_ends_the_settlement definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_parent_matches = apply_stale_turn(SettlementStep::ParentMatches(false));
        let advance_parent_matches = apply_stale_turn(SettlementStep::ParentMatches(true));
        assert(refuse_parent_matches is Conflict && advance_parent_matches is FenceParent); // checks apply_stale_turn_rule as apply_stale_turn_parent_matches with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_changed_record_ends_the_settlement definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_parent_fence = apply_stale_turn(SettlementStep::ParentFence(0));
        let advance_parent_fence = apply_stale_turn(SettlementStep::ParentFence(1));
        assert(refuse_parent_fence is Conflict && advance_parent_fence is CheckStop); // checks apply_stale_turn_rule as apply_stale_turn_parent_fence with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_changed_record_ends_the_settlement definition of stale_turns::settlement::rules::apply_stale_turn
        let multiple_parent_fence = apply_stale_turn(SettlementStep::ParentFence(2));
        assert(multiple_parent_fence is Conflict); // checks apply_stale_turn_rule as apply_stale_turn_parent_fence_multiple with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_changed_record_ends_the_settlement definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_stop_requested = apply_stale_turn(SettlementStep::StopRequested(false));
        let advance_stop_requested = apply_stale_turn(SettlementStep::StopRequested(true));
        assert(refuse_stop_requested is ReadControls && advance_stop_requested is ReadStop); // checks apply_stale_turn_rule as apply_stale_turn_stop_requested with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_settlement_reads_its_message_once definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_stop_row = apply_stale_turn(SettlementStep::StopRow(false));
        let advance_stop_row = apply_stale_turn(SettlementStep::StopRow(true));
        assert(refuse_stop_row is Conflict && advance_stop_row is CheckStopIdentity); // checks apply_stale_turn_rule as apply_stale_turn_stop_row with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_changed_record_ends_the_settlement definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_stop_matches = apply_stale_turn(SettlementStep::StopMatches(false));
        let advance_stop_matches = apply_stale_turn(SettlementStep::StopMatches(true));
        assert(refuse_stop_matches is Conflict && advance_stop_matches is ReadControls); // checks apply_stale_turn_rule as apply_stale_turn_stop_matches with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_changed_record_ends_the_settlement definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_pending_controls = apply_stale_turn(SettlementStep::PendingControls(true));
        let advance_pending_controls = apply_stale_turn(SettlementStep::PendingControls(false));
        assert(refuse_pending_controls is Conflict && advance_pending_controls is ReadAgent); // checks apply_stale_turn_rule as apply_stale_turn_pending_controls with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::only_an_unreceived_send_looks_past_a_stop_that_waits_for_it definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_agent_row = apply_stale_turn(SettlementStep::AgentRow(false));
        let advance_agent_row = apply_stale_turn(SettlementStep::AgentRow(true));
        assert(refuse_agent_row is Conflict && advance_agent_row is DecodeAgent); // checks apply_stale_turn_rule as apply_stale_turn_agent_row with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_changed_record_ends_the_settlement definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_agent_matches = apply_stale_turn(SettlementStep::AgentMatches(false));
        let advance_agent_matches = apply_stale_turn(SettlementStep::AgentMatches(true));
        assert(refuse_agent_matches is Conflict && advance_agent_matches is CheckCheckpoint); // checks apply_stale_turn_rule as apply_stale_turn_agent_matches with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_changed_record_ends_the_settlement definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_checkpoint_matches = apply_stale_turn(SettlementStep::CheckpointMatches(false));
        let advance_checkpoint_matches = apply_stale_turn(SettlementStep::CheckpointMatches(true));
        assert(refuse_checkpoint_matches is Conflict && advance_checkpoint_matches is ReadLastLog); // checks apply_stale_turn_rule as apply_stale_turn_checkpoint_matches with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_changed_record_ends_the_settlement definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_last_log_row = apply_stale_turn(SettlementStep::LastLogRow(false));
        let advance_last_log_row = apply_stale_turn(SettlementStep::LastLogRow(true));
        assert(refuse_last_log_row is Conflict && advance_last_log_row is ReadBudget); // checks apply_stale_turn_rule as apply_stale_turn_last_log_row with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_changed_record_ends_the_settlement definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_original_budget = apply_stale_turn(SettlementStep::OriginalBudget(false));
        let advance_original_budget = apply_stale_turn(SettlementStep::OriginalBudget(true));
        assert(refuse_original_budget is Publish && advance_original_budget is ValidateOriginalBudget); // checks apply_stale_turn_rule as apply_stale_turn_original_budget with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_settlement_reads_its_message_once definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_published = apply_stale_turn(SettlementStep::Published(false));
        let advance_published = apply_stale_turn(SettlementStep::Published(true));
        assert(refuse_published is EncodeReceipt && advance_published is ReadSettledBudget); // checks apply_stale_turn_rule as apply_stale_turn_published with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_settlement_reads_its_message_once definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_settled_budget_row = apply_stale_turn(SettlementStep::SettledBudgetRow(false));
        let advance_settled_budget_row = apply_stale_turn(SettlementStep::SettledBudgetRow(true));
        assert(refuse_settled_budget_row is Conflict && advance_settled_budget_row is ValidateSettledBudget); // checks apply_stale_turn_rule as apply_stale_turn_settled_budget_row with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_changed_record_ends_the_settlement definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_receipt_revision = apply_stale_turn(SettlementStep::ReceiptRevision(None));
        let advance_receipt_revision = apply_stale_turn(SettlementStep::ReceiptRevision(Some(7)));
        assert(refuse_receipt_revision is Conflict && advance_receipt_revision matches SettlementAction::WriteReceipt(7)); // checks apply_stale_turn_rule as apply_stale_turn_receipt_revision with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::each_row_is_selected_as_it_was_observed definition of stale_turns::settlement::rules::apply_stale_turn
        let refuse_receipt_write = apply_stale_turn(SettlementStep::ReceiptWrite(0));
        let advance_receipt_write = apply_stale_turn(SettlementStep::ReceiptWrite(1));
        assert(refuse_receipt_write is Conflict && advance_receipt_write is Complete); // checks apply_stale_turn_rule as apply_stale_turn_receipt_write with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_changed_record_ends_the_settlement definition of stale_turns::settlement::rules::apply_stale_turn
        let multiple_receipt_write = apply_stale_turn(SettlementStep::ReceiptWrite(2));
        assert(multiple_receipt_write is Conflict); // checks apply_stale_turn_rule as apply_stale_turn_receipt_write_multiple with stale_turn_settlement_client::settlement_steps in stale_turn_settlement::a_changed_record_ends_the_settlement definition of stale_turns::settlement::rules::apply_stale_turn
    }

}
