use cma::store::account_erasure::reference_content_rules::*;
use vstd::prelude::*;

verus! {

fn the_routes_use_exact_collection_names() {
    let log = content_route("agent_log_gates");
    let doc = content_route("cma_document_artifacts");
    let share = content_route("resource_shares");
    let receipt = content_route("resource_share_commands");
    let trigger = content_route("trigger_definition_revisions");
    let settings = content_route("platform_settings");
    let foreign = content_route("resource_shares_extra");
    assert(log is Gate && doc is Document && share is Share && receipt is ShareReceipt && trigger is TriggerRevision && settings is Settings && foreign is Unchanged); // checks account_reference_route_rule with the_routes_use_exact_collection_names in store::account_erasure::references::tests::reference_content_uses_exact_retained_fields
}

fn both_share_sources_count() {
    let accepted = share_mentions_subject(true, false);
    let audience = share_mentions_subject(false, true);
    let neither = share_mentions_subject(false, false);
    assert(accepted && audience && !neither); // checks account_share_mentions_rule with both_share_sources_count in store::account_erasure::references::tests::reference_content_uses_exact_retained_fields
}

fn a_receipt_only_can_own_a_reference() {
    let recipient = document_mentions_subject(true, false, false, false);
    let share = document_mentions_subject(false, true, false, false);
    let comment = document_mentions_subject(false, false, true, false);
    let receipt = document_mentions_subject(false, false, false, true);
    let empty = document_mentions_subject(false, false, false, false);
    assert(recipient && share && comment && receipt && !empty); // checks account_document_mentions_rule with a_receipt_only_can_own_a_reference in store::account_erasure::references::tests::reference_content_uses_exact_retained_fields
}

fn keep_only_outside_cohort() {
    let erased = keep_reference(true);
    let outside = keep_reference(false);
    assert(!erased && outside); // checks account_keep_reference_rule with keep_only_outside_cohort in store::account_erasure::references::tests::reference_content_keeps_foreign_rows_and_exact_settings_changes
}

fn budget_disables_only_after_the_last_policy_is_removed() {
    let last = budget_enabled_after_redaction(true, true, false, 0);
    let has_default = budget_enabled_after_redaction(true, true, true, 0);
    let has_owner = budget_enabled_after_redaction(true, true, false, 1);
    let unchanged = budget_enabled_after_redaction(true, false, false, 0);
    let off = budget_enabled_after_redaction(false, true, true, 1);
    assert(!last && has_default && has_owner && unchanged && !off); // checks account_budget_redaction_rule with budget_disables_only_after_the_last_policy_is_removed in store::account_erasure::references::tests::reference_content_keeps_foreign_rows_and_exact_settings_changes
}

fn only_the_changed_field_or_erased_actor_loses_attribution() {
    let actor = settings_entry_removed("arbitrary", true, false, false);
    let owner = settings_entry_removed("owner_overrides", false, true, false);
    let spend = settings_entry_removed("spend_controls", false, false, true);
    let foreign = settings_entry_removed("another", false, true, true);
    let unchanged = settings_entry_removed("spend_controls", false, true, false);
    assert(actor && owner && spend && !foreign && !unchanged); // checks account_settings_attribution_rule with only_the_changed_field_or_erased_actor_loses_attribution in store::account_erasure::references::tests::reference_content_keeps_foreign_rows_and_exact_settings_changes
}

fn only_the_observed_route_can_redact() {
    let gate = observed_content_route(ContentRoute::Gate, false);
    let unreferenced = observed_content_route(ContentRoute::Document, false);
    let foreign = observed_content_route(ContentRoute::Unchanged, true);
    let share = observed_content_route(ContentRoute::Share, true);
    assert(gate is Gate && unreferenced is Unchanged && foreign is Unchanged && share is Share); // checks account_observed_content_route_rule with only_the_observed_route_can_redact in store::account_erasure::references::tests::reference_content_uses_exact_retained_fields
}

}
