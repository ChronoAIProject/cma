use cma_core_store::sandbox_storage::maintenance_reconciliation::rules::{
    maintenance_readback_event, maintenance_readback_query,
};

#[test]
fn readback_queries_the_original_sandbox() {
    assert_eq!(
        maintenance_readback_query("sbx-original"),
        ("_id", "sbx-original")
    );
    assert_eq!(
        maintenance_readback_query("sbx-other"),
        ("_id", "sbx-other")
    );
}

#[test]
fn event_readback_requires_the_exact_original_aggregate() {
    let expected = ("sbx-fixture", 7_u64);
    let other = ("sbx-fixture", 8_u64);
    assert_eq!(
        maintenance_readback_event(&expected, Some(&expected), Some(19), |a, b| a == b),
        Some(19)
    );
    assert_eq!(
        maintenance_readback_event(&expected, Some(&other), Some(19), |a, b| a == b),
        None
    );
    assert_eq!(
        maintenance_readback_event(&expected, None, Some(19), |a, b| a == b),
        None
    );
    assert_eq!(
        maintenance_readback_event(&expected, Some(&expected), None::<u64>, |a, b| a == b),
        None
    );
}
