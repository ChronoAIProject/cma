use cma_kit_mongo::transactions::CommitResolution;
use cma_core_store::turn_timeout_publication::rules::{
    command_current, command_open, commit_action, receipt_confirmed, competing_commands, confirm_commit, parent_allows, parent_fence,
    receipt_fields, receipt_write,
    CommitAction, ConfirmationFailure,
};
use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;
use vstd::prelude::*;

verus! {

fn parent_custody_uses_owner_and_status(expected: &str, observed: &str, status: &str) {
    let actual = parent_allows(expected, observed, status);
    let active = parent_allows("owner-a", "owner-a", "active");
    let paused = parent_allows("owner-a", "owner-a", "paused");
    let changed_owner = parent_allows("owner-a", "owner-b", "active");
    let retiring = parent_allows("owner-a", "owner-a", "retiring");
    let retired = parent_allows("owner-a", "owner-a", "retired");
    let ghost exact = actual == (expected@ == observed@ && status@ != "retiring"@ && status@ != "retired"@);
    assert(exact && active && paused && !changed_owner && !retiring && !retired); // checks turn_timeout_parent_rule with turn_timeout_publication_client::parent_custody_uses_owner_and_status in turn_timeout_publication::parent_write_checks_exact_owner_status_and_revision
}

fn parent_fence_retains_observed_revision(id: &str, revision: i64) {
    let observed = parent_fence(id, revision);
    let last = parent_fence("sbx-a", i64::MAX);
    assert(observed.id@ == id@ && observed.revision == revision && last.id@ == "sbx-a"@ && last.revision == i64::MAX && last.counter@ == "turn_policy_parent_fence"@ && last.increment == 1); // checks turn_timeout_fence_rule with turn_timeout_publication_client::parent_fence_retains_observed_revision in turn_timeout_publication::parent_write_checks_exact_owner_status_and_revision
}

fn competing_commands_omit_the_target_and_message_input(agent: &str, command: &str) {
    let actual = competing_commands(agent, command);
    let example = competing_commands("agt-a", "cmd-a");
    let ghost original_ids = actual.agent@ == agent@ && actual.command@ == command@;
    let ghost exact = example.agent@ == "agt-a"@ && example.command@ == "cmd-a"@
        && example.statuses@[0]@ == "queued"@ && example.statuses@[1]@ == "in_progress"@
        && example.statuses@[2]@ == "waiting_action"@;
    assert(original_ids && exact && example.kind_field@ == "record.receipt.envelope.command.type"@ && example.excluded_kind@ == "message"@); // checks turn_timeout_competing_rule with turn_timeout_publication_client::competing_commands_omit_the_target_and_message_input in turn_timeout_publication::competing_read_preserves_nonmessage_exclusion
}

fn receipt_preserves_the_exact_terminal_identity(action: &str, fingerprint: &str, agent: &str, sequence: i64) {
    let fields = receipt_fields(action, fingerprint, agent, sequence);
    let example = receipt_fields("update-a", "fingerprint-a", "agt-a", i64::MAX);
    let ghost exact = fields.action@ == action@ && fields.fingerprint@ == fingerprint@ && fields.agent@ == agent@ && fields.sequence == sequence;
    let ghost literal = example.version == 1 && example.action@ == "update-a"@ && example.fingerprint@ == "fingerprint-a"@ && example.agent@ == "agt-a"@ && example.sequence == i64::MAX;
    assert(exact && literal); // checks turn_timeout_receipt_rule with turn_timeout_publication_client::receipt_preserves_the_exact_terminal_identity in turn_timeout_publication::receipt_retains_exact_bson_and_numeric_refusals
}

fn commit_action_preserves_the_known_outcome(error: u8) {
    let success = commit_action::<u8>(CommitResolution::Committed);
    let retry = commit_action(CommitResolution::Retry(31u8));
    let unknown = commit_action(CommitResolution::Unknown(21u8));
    let failed = commit_action(CommitResolution::Failed(error));
    let ghost carried = failed matches CommitAction::Failed(retained) && retained == error;
    assert(success is Published && retry is Conflict && unknown is CheckReceipt && carried); // checks turn_timeout_commit_rule with turn_timeout_publication_client::commit_action_preserves_the_known_outcome in turn_timeout_publication::settlement_commit_requires_readback_only_when_unknown
}

fn confirmation_preserves_the_original_result(error: u8) {
    let observed = confirm_commit::<u8>(Ok(true));
    let missing = confirm_commit::<u8>(Ok(false));
    let refused = confirm_commit(Err(error));
    let ghost unconfirmed = missing matches Err(ConfirmationFailure::Unconfirmed(message))
        && message@ == "turn policy commit outcome unconfirmed"@;
    assert(observed == Ok(()) && unconfirmed && refused == Err(ConfirmationFailure::Read(error))); // checks turn_timeout_confirmation_rule with turn_timeout_publication_client::confirmation_preserves_the_original_result in turn_timeout_publication::settlement_commit_requires_readback_only_when_unknown
}

fn command_requires_both_markers_absent(receipt: bool, seal: bool) {
    let actual = command_open(receipt, seal);
    let ready = command_open(false, false);
    let published = command_open(true, false);
    let sealed = command_open(false, true);
    let both = command_open(true, true);
    assert(actual == (!receipt && !seal) && ready && !published && !sealed && !both); // checks turn_timeout_command_open_rule with turn_timeout_publication_client::command_requires_both_markers_absent in turn_timeout_publication::receipt_update_requires_the_exact_command_and_absent_markers
}

fn receipt_write_requires_the_settled_revision(command: &str, revision: i64) {
    let actual = receipt_write(command, revision);
    let last = receipt_write("cmd-a", i64::MAX);
    let ghost same = actual.command@ == command@ && actual.revision == revision;
    let ghost exact = last.command@ == "cmd-a"@ && last.revision == i64::MAX;
    assert(same && exact && !actual.exists && last.receipt_field@ == "turn_policy_publication"@); // checks turn_timeout_receipt_write_rule with turn_timeout_publication_client::receipt_write_requires_the_settled_revision in turn_timeout_publication::receipt_update_requires_the_exact_command_and_absent_markers
}

fn same_record(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right)
{ *left == *right }

fn a_settling_command_keeps_its_record_and_has_no_marker() {
    let own = command_current(&4u8, &4u8, same_record, false, false);
    let changed = command_current(&5u8, &4u8, same_record, false, false);
    let settled = command_current(&4u8, &4u8, same_record, true, false);
    let sealed = command_current(&4u8, &4u8, same_record, false, true);
    assert(own && !changed && !settled && !sealed); // checks turn_timeout_command_current_rule with turn_timeout_publication_client::a_settling_command_keeps_its_record_and_has_no_marker in turn_timeout_publication::a_settling_command_needs_its_own_record_and_no_marker
}

fn a_receipt_confirms_only_a_failed_command() {
    let failed = receipt_confirmed(true, || -> (r: Option<AgentResponseStatus>) ensures r == Some(AgentResponseStatus::Failed) { Some(AgentResponseStatus::Failed) });
    let foreign = receipt_confirmed(false, || -> (r: Option<AgentResponseStatus>) ensures r == Some(AgentResponseStatus::Failed) { Some(AgentResponseStatus::Failed) });
    let completed = receipt_confirmed(true, || -> (r: Option<AgentResponseStatus>) ensures r == Some(AgentResponseStatus::Completed) { Some(AgentResponseStatus::Completed) });
    let unread = receipt_confirmed(true, || -> (r: Option<AgentResponseStatus>) ensures r is None { None });
    assert(failed && !foreign && !completed && !unread); // checks turn_timeout_receipt_confirmed_rule with turn_timeout_publication_client::a_receipt_confirms_only_a_failed_command in turn_timeout_publication::a_receipt_confirms_only_its_own_failed_command
}

fn a_vague_record_or_status_is_no_answer() {
    use cma_core_store::turn_timeout_publication::rules::{single_record_answer, single_status_answer};
    let same = |left: &u8, right: &u8| -> (r: bool) ensures r || !r { true };
    assert(!single_record_answer(same, &4u8, &4u8));
    let status = || -> (r: Option<AgentResponseStatus>) ensures r is Some || r is None { None };
    assert(status.ensures((), Some(AgentResponseStatus::Failed)) && status.ensures((), None));
    assert(!single_status_answer(status));
    let unread = receipt_confirmed(false, status);
    assert(!unread);
}

/// The same record has one answer.
proof fn a_settling_command_has_one_answer<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    stored: &'a T, expected: &'a T, equal: F, receipt: bool, history_seal: bool, one: bool, other: bool,
)
    requires
        cma_core_store::turn_timeout_publication::rules::single_record_answer(equal, stored, expected),
        cma_core_store::turn_timeout_publication::rules::turn_timeout_command_current_rule(stored, expected, equal, receipt, history_seal, one),
        cma_core_store::turn_timeout_publication::rules::turn_timeout_command_current_rule(stored, expected, equal, receipt, history_seal, other),
    ensures
        one == other,
{
}

/// The same receipt with the same status has one answer.
proof fn a_confirmation_has_one_answer<S: FnOnce() -> Option<AgentResponseStatus>>(
    receipt: bool, status: S, one: bool, other: bool,
)
    requires
        receipt ==> cma_core_store::turn_timeout_publication::rules::single_status_answer(status),
        cma_core_store::turn_timeout_publication::rules::turn_timeout_receipt_confirmed_rule(receipt, status, one),
        cma_core_store::turn_timeout_publication::rules::turn_timeout_receipt_confirmed_rule(receipt, status, other),
    ensures
        one == other,
{
}

}
