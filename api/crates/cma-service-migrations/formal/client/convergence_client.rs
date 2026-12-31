use cma_service_migrations::{
    convergence_action, convergence_counters, convergence_document, convergence_identity,
    convergence_integer, convergence_nonempty, convergence_shard, convergence_work,
    convergence_write_confirmed, needs_revive_bootstrap, paused_recovery_unset,
    requires_predecessor_inventory, revive_drained, revive_row_identifier, suspended_runtime,
    ConvergenceAction, ConvergenceDocument, ConvergenceShard, StoredConvergenceInteger,
};
use vstd::prelude::*;

verus! {

pub fn legacy_status_maps_to_the_required_custody_response() {
    let rotating = convergence_action("credential_rotating");
    let recovering = convergence_action("reviving");
    let other = convergence_action("provisioning");
    assert(rotating is KeepActive && recovering is ReturnPaused && other is FailProvisioning); // checks convergence_action_rule as convergence-action with convergence::legacy_status_maps_to_the_required_custody_response in convergence_rules::tests::convergence_keeps_the_correct_custody
    let retained = convergence_work(ConvergenceAction::KeepActive);
    let paused = convergence_work(ConvergenceAction::ReturnPaused);
    let failed = convergence_work(ConvergenceAction::FailProvisioning);
    assert(retained.status@ == "active"@ && !retained.clear_operation && !retained.release_owner_slot && paused.status@ == "paused"@ && paused.clear_operation && !paused.release_owner_slot && failed.status@ == "failed"@ && failed.clear_operation && failed.release_owner_slot); // checks convergence_work_rule as convergence-work with convergence::legacy_status_maps_to_the_required_custody_response in convergence_rules::tests::convergence_keeps_the_correct_custody
}

pub fn convergence_requires_the_same_row_owner_and_revision() {
    let same = convergence_identity("sandbox", "owner", "sandbox", "owner");
    let different_owner = convergence_identity("sandbox", "owner", "sandbox", "other");
    let different_sandbox = convergence_identity("sandbox", "owner", "other", "owner");
    assert(same && !different_owner && !different_sandbox); // checks convergence_identity_rule as convergence-identity with convergence::convergence_requires_the_same_row_owner_and_revision in convergence_rules::tests::convergence_rejects_wrong_identity_and_counts
    let current = convergence_counters(5, 5, 9);
    let stale = convergence_counters(5, 4, 9);
    let exhausted = convergence_counters(5, 5, i64::MAX);
    assert(current == Some((6, 10)) && stale.is_none() && exhausted.is_none()); // checks convergence_counters_rule as convergence-counters with convergence::convergence_requires_the_same_row_owner_and_revision in convergence_rules::tests::convergence_rejects_wrong_identity_and_counts
    let none = convergence_write_confirmed(0);
    let one = convergence_write_confirmed(1);
    let many = convergence_write_confirmed(2);
    assert(one && !none && !many); // checks convergence_write_rule as convergence-write with convergence::convergence_requires_the_same_row_owner_and_revision in convergence_rules::tests::convergence_rejects_wrong_identity_and_counts
}

pub fn convergence_preserves_the_decoded_field() {
    proof! { reveal_strlit(""); reveal_strlit("text"); }
    let text = convergence_nonempty(Some("text"));
    let empty = convergence_nonempty(Some(""));
    assert(text == Some("text") && empty.is_none()); // checks convergence_nonempty_rule as convergence-nonempty with convergence::convergence_preserves_the_decoded_field in convergence_rules::tests::convergence_projects_typed_fields
    let narrow = convergence_integer(StoredConvergenceInteger::Narrow(-21));
    let wide = convergence_integer(StoredConvergenceInteger::Wide(4_294_967_296));
    let invalid = convergence_integer(StoredConvergenceInteger::Invalid);
    assert(narrow == Some(-21i64) && wide == Some(4_294_967_296i64) && invalid.is_none()); // checks convergence_integer_rule as convergence-integer with convergence::convergence_preserves_the_decoded_field in convergence_rules::tests::convergence_projects_typed_fields
    let absent = convergence_document(ConvergenceDocument::<u8>::Absent);
    let present = convergence_document(ConvergenceDocument::Present(91u8));
    let malformed = convergence_document(ConvergenceDocument::<u8>::Invalid);
    assert(absent == Ok(None) && present == Ok(Some(91u8)) && (malformed matches Err(error) && error@ == "invalid legacy sandbox record"@)); // checks convergence_document_rule as convergence-document with convergence::convergence_preserves_the_decoded_field in convergence_rules::tests::convergence_projects_typed_fields
}

pub fn paused_marks_only_a_known_home_and_uses_a_present_shard() {
    let domain = 19u8;
    let retained = suspended_runtime(Some(&domain), true);
    let unknown = suspended_runtime(Some(&domain), false);
    assert(retained == Some(&domain) && unknown.is_none()); // checks suspended_runtime_rule as convergence-suspended-runtime with convergence::paused_marks_only_a_known_home_and_uses_a_present_shard in convergence_rules::tests::convergence_keeps_the_correct_custody
    let recovery = paused_recovery_unset(Some(&domain));
    let no_recovery = paused_recovery_unset::<u8>(None);
    assert((recovery matches Some(path) && path@ == "record.lifecycle.home_recovery.resume_pause"@) && no_recovery.is_none()); // checks paused_recovery_rule as convergence-paused-recovery with convergence::paused_marks_only_a_known_home_and_uses_a_present_shard in convergence_rules::tests::convergence_keeps_the_correct_custody
    let stored = convergence_shard(Some(32u8));
    let derive = convergence_shard::<u8>(None);
    assert((stored matches ConvergenceShard::Preserve(shard) && shard == 32u8) && derive is DeriveFromId); // checks convergence_shard_rule as convergence-shard with convergence::paused_marks_only_a_known_home_and_uses_a_present_shard in convergence_rules::tests::convergence_keeps_the_correct_custody
}

pub fn predecessor_and_drain_receipts_control_cutover() {
    let pending = requires_predecessor_inventory(false);
    let completed = requires_predecessor_inventory(true);
    assert(pending && !completed); // checks convergence_inventory_rule as convergence-inventory with convergence::predecessor_and_drain_receipts_control_cutover in convergence_rules::tests::no_ready_cutover_with_unfinished_revive
    let running = needs_revive_bootstrap(Some("bootstrap"), "bootstrap", true);
    let ready = needs_revive_bootstrap(Some("other"), "bootstrap", true);
    let absent = needs_revive_bootstrap(None, "bootstrap", false);
    assert(running && !ready && absent); // checks revive_bootstrap_rule as revive-bootstrap with convergence::predecessor_and_drain_receipts_control_cutover in convergence_rules::tests::no_ready_cutover_with_unfinished_revive
    let drained = revive_drained(0);
    let still_present = revive_drained(1);
    assert(drained && !still_present); // checks revive_drain_rule as revive-drain with convergence::predecessor_and_drain_receipts_control_cutover in convergence_rules::tests::no_ready_cutover_with_unfinished_revive
    let identifier = revive_row_identifier(Some(17u8));
    let missing = revive_row_identifier::<u8>(None);
    assert(identifier is Ok && identifier->Ok_0 == 17u8 && missing is Err); // checks revive_row_identity_rule as revive-row-identity with convergence::predecessor_and_drain_receipts_control_cutover in convergence_rules::tests::no_ready_cutover_with_unfinished_revive
}

}
