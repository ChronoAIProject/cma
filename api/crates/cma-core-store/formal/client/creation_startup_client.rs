use cma_core_store::creation_startup::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_creation_startup_schema() {
    let plan = creation_startup_schema();
    let ghost exact = plan.collection@ == "sandbox_creation_proofs"@
        && plan.owner_index@ == "creation_proof_owner"@
        && plan.owner_keys@[0].0@ == "owner"@ && plan.owner_keys@[1].0@ == "_id"@
        && plan.pending_keys@[2].0@ == "lease_until"@ && plan.pending_keys@[2].1 == 1;
    assert(exact); // checks creation_startup_schema_rule with creation_startup_client::check_creation_startup_schema in creation_startup::schema_preserves_both_creation_indexes
}

pub fn check_creation_coverage_prepared() {
    let healthy = coverage_prepared(CoverageHealth::Healthy);
    let held = coverage_prepared(CoverageHealth::Held);
    let missing = coverage_prepared(CoverageHealth::Missing);
    let invalid = coverage_prepared(CoverageHealth::Invalid);
    assert(healthy && held && !missing && !invalid); // checks creation_coverage_prepared_rule with creation_startup_client::check_creation_coverage_prepared in creation_startup::only_existing_healthy_or_held_coverage_is_prepared
}

pub fn check_creation_coverage_startup() {
    let healthy = startup_coverage(CoverageHealth::Healthy);
    let held = startup_coverage(CoverageHealth::Held);
    let refused = startup_coverage(CoverageHealth::Missing);
    let invalid = startup_coverage(CoverageHealth::Invalid);
    let ghost exact = healthy == Ok(CoverageStartup { held: false, pending_hold: false })
        && held == Ok(CoverageStartup { held: true, pending_hold: false })
        && refused is Err && invalid == Ok(CoverageStartup { held: true, pending_hold: true });
    assert(exact); // checks creation_coverage_startup_rule with creation_startup_client::check_creation_coverage_startup in creation_startup::activation_requires_a_record_and_invalid_coverage_holds
}

}
