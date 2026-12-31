use cma_core_store::creation_startup::rules::*;

#[test]
fn schema_preserves_both_creation_indexes() {
    let schema = creation_startup_schema();
    assert_eq!(schema.collection, "sandbox_creation_proofs");
    assert_eq!(schema.owner_index, "creation_proof_owner");
    assert_eq!(schema.owner_keys, [("owner", 1), ("_id", 1)]);
    assert_eq!(schema.pending_index, "creation_proof_pending_lease");
    assert_eq!(
        schema.pending_keys,
        [("epoch", 1), ("state.kind", 1), ("lease_until", 1)]
    );
}

#[test]
fn only_existing_healthy_or_held_coverage_is_prepared() {
    assert!(coverage_prepared(CoverageHealth::Healthy));
    assert!(coverage_prepared(CoverageHealth::Held));
    assert!(!coverage_prepared(CoverageHealth::Invalid));
    assert!(!coverage_prepared(CoverageHealth::Missing));
}

#[test]
fn activation_requires_a_record_and_invalid_coverage_holds() {
    assert_eq!(
        startup_coverage(CoverageHealth::Healthy),
        Ok(CoverageStartup {
            held: false,
            pending_hold: false
        })
    );
    assert_eq!(
        startup_coverage(CoverageHealth::Held),
        Ok(CoverageStartup {
            held: true,
            pending_hold: false
        })
    );
    assert_eq!(
        startup_coverage(CoverageHealth::Missing),
        Err(MissingCreationCoverage)
    );
    assert_eq!(
        startup_coverage(CoverageHealth::Invalid),
        Ok(CoverageStartup {
            held: true,
            pending_hold: true
        })
    );
}
