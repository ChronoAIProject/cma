use cma_kit_mongo::migration_ledger::{claim_allowed, completion_confirmed, migration_index, ClaimObservation, ClaimRefusal};

verus! {

pub fn check_migration_id_selection() {
    let ids = ["first-v1", "shared-v2", "shared-v2"];
    let matching = migration_index(&ids, "shared-v2");
    let absent = migration_index(&ids, "shared");
    assert(ids@ =~= seq!["first-v1", "shared-v2", "shared-v2"]);
    assert(matching == Some(1) && absent.is_none()); // checks migration_index_rule with check_migration_id_selection in migration_ledger::migration_selection_requires_the_exact_identifier
}

pub fn check_claim_eligibility() {
    let unsettled = claim_allowed(ClaimObservation::AbortBarrier { unsettled: true });
    let settled = claim_allowed(ClaimObservation::AbortBarrier { unsettled: false });
    let completed = claim_allowed(ClaimObservation::Manifest { complete: true });
    let incomplete = claim_allowed(ClaimObservation::Manifest { complete: false });
    assert(unsettled == Err(ClaimRefusal::Unsettled) && settled == Ok(()) && completed == Err(ClaimRefusal::Completed) && incomplete == Ok(())); // checks claim_allowed_rule with check_claim_eligibility in migration_ledger::claim_rejects_unsettled_barriers_and_completed_manifests
}

pub fn check_durable_completion(manifest: bool, receipt: bool) {
    let result = completion_confirmed(manifest, receipt);
    assert((result == Ok(true)) == (manifest && receipt) && (result == Ok(false)) == !manifest && (result == Err("completion receipt missing")) == (manifest && !receipt)); // checks completion_confirmed_rule with check_durable_completion in migration_ledger::completion_requires_a_durable_receipt
}

}
