use cma::store::account_erasure::batch_rules::{abort_removal, confirmed_removal, redact_as_profile, redaction_effect, redaction_input, remaining_row, removal_route, removed_page, row_membership, Redaction, RedactionInput, RemainingRow};
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

fn a_staging_error_takes_the_abort_path() {
    let refused = abort_removal(&Err::<(u64, u64), _>(17u8));
    let staged = abort_removal(&Ok::<_, u8>((4u64, 7u64)));
    assert(refused && !staged); // checks erasure_abort_removal_rule with a_staging_error_takes_the_abort_path in store::account_erasure::batch_rules_tests::execution_removal_preserves_the_staging_and_commit_results
}

fn a_protected_row_requires_authorship_and_exact_selection() {
    let note = row_membership("agent_message_feedback", true, true, None);
    let selected = row_membership("agent_suggestions", true, true, Some(true));
    let foreign = row_membership("agent_message_feedback", true, true, Some(false));
    let linked = row_membership("agent_suggestions", false, true, Some(true));
    let ordinary = row_membership("agents", true, true, Some(true));
    let unprotected = row_membership("agents", false, false, Some(true));
    assert(note is ReadSelector && selected is Included && foreign is Excluded && linked is Excluded && ordinary is Excluded && unprotected is Included); // checks erasure_row_membership_rule with a_protected_row_requires_authorship_and_exact_selection in store::account_erasure::batch_rules_tests::protection_is_bypassed_only_for_personally_authored_rows
}

fn only_an_acknowledged_delete_releases_the_exact_count() {
    let committed = confirmed_removal::<(), _>(CommitResolution::Committed, 9u64);
    let empty = confirmed_removal::<(), _>(CommitResolution::Committed, 0u64);
    let unknown = confirmed_removal(CommitResolution::Unknown(()), 9);
    let retry = confirmed_removal(CommitResolution::Retry(()), 9);
    let failed = confirmed_removal(CommitResolution::Failed(()), 9);
    let counts = (4u64, 7u64);
    let execution = confirmed_removal::<(), _>(CommitResolution::Committed, counts);
    let uncertain = confirmed_removal(CommitResolution::Unknown(()), counts);
    assert(committed == Some(9) && empty == Some(0) && unknown is None && retry is None && failed is None && execution == Some((4, 7)) && uncertain is None); // checks erasure_companion_commit_rule with only_an_acknowledged_delete_releases_the_exact_count in store::account_erasure::batch_rules_tests::companion_erasure_publishes_only_the_acknowledged_delete_count
}

fn a_content_redaction_cannot_reuse_the_preupdate_row() {
    let read = redaction_input(Redaction::Updated, 1u64, None);
    let absent = redaction_input(Redaction::Updated, 1u64, Some(None));
    let fresh = redaction_input(Redaction::Updated, 1u64, Some(Some(2u64)));
    let original = redaction_input(Redaction::Unchanged, 1u64, Some(Some(2u64)));
    let conflict = redaction_input(Redaction::Conflict, 1u64, Some(Some(2u64)));
    let waiting = redaction_input(Redaction::Waiting, 1u64, None);
    let ghost used_fresh = fresh matches RedactionInput::Use { row, already_counted: true } && row == 2;
    let ghost used_original = original matches RedactionInput::Use { row, already_counted: false } && row == 1;
    assert(read is ReadFresh && absent is Stop && used_fresh && used_original && conflict is Stop && waiting is Stop); // checks erasure_redaction_input_rule with a_content_redaction_cannot_reuse_the_preupdate_row in store::account_erasure::batch_rules_tests::an_identity_update_uses_only_the_fresh_row_and_preserves_its_count
}

fn use_profile_redaction_for_each_profile_and_revision() {
    let agent = redact_as_profile("agent_profiles");
    let workspace = redact_as_profile("workspace_profiles");
    let sandbox = redact_as_profile("sandbox_profiles");
    let agent_revision = redact_as_profile("agent_profile_revisions");
    let workspace_revision = redact_as_profile("workspace_profile_revisions");
    let sandbox_revision = redact_as_profile("sandbox_profile_revisions");
    let similar = redact_as_profile("agent_profile_revision");
    let log = redact_as_profile("agent_log");
    assert(agent && workspace && sandbox && agent_revision && workspace_revision && sandbox_revision && !similar && !log); // checks erasure_profile_redaction_rule with use_profile_redaction_for_each_profile_and_revision in store::account_erasure::batch_rules_tests::only_the_six_profile_collections_use_the_profile_route
}

fn preserve_the_drain_restart_and_never_recount_an_update() {
    let count = redaction_effect(Redaction::Updated, false);
    let duplicate = redaction_effect(Redaction::Updated, true);
    let unchanged = redaction_effect(Redaction::Unchanged, false);
    let deleted = redaction_effect(Redaction::Deleted, true);
    let conflict = redaction_effect(Redaction::Conflict, false);
    let waiting = redaction_effect(Redaction::Waiting, false);
    let drain = redaction_effect(Redaction::DrainRequired, true);
    assert(count is CountRedacted && duplicate is None && unchanged is None && deleted is CountDeleted && conflict is Retry && waiting is Wait && drain is RestartDrain); // checks erasure_redaction_effect_rule with preserve_the_drain_restart_and_never_recount_an_update in store::account_erasure::batch_rules_tests::redaction_counts_once_and_carries_each_retry_and_drain_result
}

fn each_collection_carries_its_actual_delete_route() {
    let observer = removal_route("agent_read_observers_v1", false, false);
    let sandbox = removal_route("sandboxes", false, false);
    let usage = removal_route("sandbox_usage_events", false, false);
    let billing = removal_route("sandbox_billing_state", false, false);
    let consent = removal_route("users", true, false);
    let users = removal_route("users", false, false);
    let empty = removal_route("users", true, true);
    let log = removal_route("agent_log", false, false);
    let guild = removal_route("guild_shares", false, false);
    let chart = removal_route("sandbox_usage_report_charts", false, false);
    let row = removal_route("sandbox_usage_report_rows", false, false);
    let jobs = removal_route("sandbox_usage_report_jobs", false, false);
    assert(observer.filter is UnretainedObserver && sandbox.filter is Sandbox && sandbox.write is Sandbox && usage.filter is Usage && billing.filter is Billing && consent.write is RetainConsents && users.write is Many && empty.write is Noop && log.write is SourceLog && guild.write is GuildShare && chart.invalidate_reports && row.invalidate_reports && !jobs.invalidate_reports); // checks erasure_removal_route_rule with each_collection_carries_its_actual_delete_route in store::account_erasure::batch_rules_tests::the_removal_route_selects_each_exact_filter_and_side_effect
}

fn mismatched_counts_must_recheck_remaining_rows() {
    let exact = removed_page(4, 4, None);
    let zero = removed_page(0, 4, None);
    let short = removed_page(3, 4, None);
    let long = removed_page(5, 4, None);
    let missing = removed_page(3, 4, Some(0));
    let present = removed_page(3, 4, Some(1));
    assert(exact.count == Some(4) && !exact.read_remaining && zero.count is None && zero.read_remaining && short.count == Some(3) && short.read_remaining && long.count == Some(5) && long.read_remaining && !missing.retry && present.retry); // checks erasure_removed_page_rule with mismatched_counts_must_recheck_remaining_rows in store::account_erasure::batch_rules_tests::a_short_or_long_delete_checks_remaining_rows_and_only_counts_its_actual_result
}

fn a_remaining_hold_blocks_the_exact_owner_only() {
    let clear = remaining_row(None::<u64>, Some(Some(11u64)));
    let unread = remaining_row::<_, u64>(Some(7u64), None);
    let unmatched = remaining_row::<_, u64>(Some(7u64), Some(None));
    let block = remaining_row(Some(7u64), Some(Some(11u64)));
    let ghost exact = block matches RemainingRow::Block { owner, reason } && owner == 11 && reason == 7;
    let ghost read = unread matches RemainingRow::ReadOwner(reason) && reason == 7;
    assert(clear is Continue && read && unmatched is Continue && exact); // checks erasure_remaining_row_rule with a_remaining_hold_blocks_the_exact_owner_only in store::account_erasure::batch_rules_tests::a_remaining_hold_uses_only_its_attributed_owner
}

}
