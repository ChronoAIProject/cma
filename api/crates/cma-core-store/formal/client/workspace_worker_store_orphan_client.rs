use cma_core_store::workspace_worker_store::orphan_rules::*;
use vstd::prelude::*;

verus! {

pub fn keeps_same_owner_and_reports_the_reason_for_deferral() {
    let missing = deferral_reason("owner-a", None);
    let foreign = deferral_reason("owner-a", Some("owner-b"));
    let present = deferral_reason("owner-a", Some("owner-a"));
    assert(missing.is_some() && missing.unwrap()@ == "missing_parent"@ && foreign.is_some() && foreign.unwrap()@ == "owner_mismatch"@ && present.is_none()); // checks orphan_reason_matches with workspace_worker_store_orphan_client::keeps_same_owner_and_reports_the_reason_for_deferral in workspace_worker_store::workspace_orphan_deferral_rules_preserve_owner_and_boundaries
}

pub fn deferral_revision_advances_once_and_refuses_overflow() {
    let first = deferral_revision(0);
    let largest = deferral_revision(i64::MAX - 1);
    let overflow = deferral_revision(i64::MAX);
    assert(first == Some(1) && largest == Some(i64::MAX) && overflow.is_none()); // checks orphan_revision_succeeds with workspace_worker_store_orphan_client::deferral_revision_advances_once_and_refuses_overflow in workspace_worker_store::workspace_orphan_deferral_rules_preserve_owner_and_boundaries
}

pub fn one_modified_row_is_the_only_recorded_deferral() {
    let missed = deferral_was_applied(0);
    let applied = deferral_was_applied(1);
    let two = deferral_was_applied(2);
    assert(!missed && applied && !two); // checks one_orphan_deferral with workspace_worker_store_orphan_client::one_modified_row_is_the_only_recorded_deferral in workspace_worker_store::workspace_orphan_deferral_rules_preserve_owner_and_boundaries
}

}
