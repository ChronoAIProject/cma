use cma_sandbox_adapter::native_home_snapshot_policy::*;
use vstd::prelude::*;

verus! {

pub fn snapshot_preserves_original_observed_evidence() {
    proof { reveal_strlit("retained"); reveal_strlit("changed"); }
    let added = snapshot_retains_evidence(None, Some("retained"));
    let same = snapshot_retains_evidence(Some("retained"), Some("retained"));
    let lost = snapshot_retains_evidence(Some("retained"), None);
    let changed = snapshot_retains_evidence(Some("retained"), Some("changed"));
    assert(added && same && !lost && !changed); // checks snapshot_retains_evidence_rule with native_home_snapshot::snapshot_preserves_original_observed_evidence in native_home_snapshot::snapshot_validation_preserves_typed_refusals
}

pub fn readiness_may_advance_but_never_regress() {
    let pending = snapshot_ready_progress(false, false);
    let advanced = snapshot_ready_progress(false, true);
    let retained = snapshot_ready_progress(true, true);
    let regressed = snapshot_ready_progress(true, false);
    assert(pending && advanced && retained && !regressed); // checks snapshot_ready_progress_rule with native_home_snapshot::readiness_may_advance_but_never_regress in native_home_snapshot::snapshot_validation_preserves_typed_refusals
}

pub fn the_source_is_only_needed_before_the_creation_cut() {
    let needed = snapshot_requires_source(None);
    let retained = snapshot_requires_source(Some("2025-01-01T00:00:00Z"));
    assert(needed && !retained); // checks snapshot_requires_source_rule with native_home_snapshot::the_source_is_only_needed_before_the_creation_cut in native_home_snapshot::snapshot_validation_preserves_typed_refusals
}

pub fn content_lookup_uses_the_actual_bound_content_name() {
    let name = snapshot_content_lookup(Some("content"), false);
    let pending = snapshot_content_lookup(None, false);
    let missing = snapshot_content_lookup(None, true);
    proof {
        let correct = match name {
            SnapshotContentLookup::Named(actual) => actual@ == "content"@,
            _ => false,
        };
        assert(correct && pending is Pending && missing is MissingReadyContent); // checks snapshot_content_lookup_rule with native_home_snapshot::content_lookup_uses_the_actual_bound_content_name in native_home_snapshot::snapshot_validation_preserves_typed_refusals
    }
}

pub fn ready_requires_a_returned_handle() {
    let waiting = snapshot_has_ready_handle(false, None);
    let ready = snapshot_has_ready_handle(true, Some("handle"));
    let missing = snapshot_has_ready_handle(true, None);
    assert(waiting && ready && !missing); // checks snapshot_has_ready_handle_rule with native_home_snapshot::ready_requires_a_returned_handle in native_home_snapshot::snapshot_validation_preserves_typed_refusals
}

}
