use cma_core_store::agent_capacity_recovery::lineage_bounds::{
    recovery_lineage_budget_step, recovery_lineage_page, LineagePage,
};

#[test]
fn page_outcome_uses_the_exact_limit() {
    assert_eq!(recovery_lineage_page(0, 128), LineagePage::Complete);
    assert_eq!(recovery_lineage_page(127, 128), LineagePage::Complete);
    assert_eq!(recovery_lineage_page(128, 128), LineagePage::Continue);
    assert_eq!(recovery_lineage_page(129, 128), LineagePage::Oversized);
}

#[test]
fn child_budget_accepts_exact_caps_and_refuses_excess() {
    let max_bytes = 8 * 1024 * 1024;
    let last = recovery_lineage_budget_step(511, max_bytes - 2, 2, 512, max_bytes);
    assert_eq!(last, Some((512, max_bytes)));
    assert_eq!(
        recovery_lineage_budget_step(512, 0, 1, 512, max_bytes),
        None
    );
    assert_eq!(
        recovery_lineage_budget_step(0, max_bytes, 1, 512, max_bytes),
        None
    );
    assert_eq!(
        recovery_lineage_budget_step(0, usize::MAX, 1, 512, usize::MAX),
        None
    );
}
