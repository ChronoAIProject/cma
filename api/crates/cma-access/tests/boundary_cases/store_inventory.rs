#[test]
fn inventory_read_bounds_preserve_inclusive_and_exclusive_limits() {
    use cma_access::{
        store_inventory::{
            inventory_fence_count_allowed, sandbox_fence_bounds, sandbox_fence_shares_allowed,
        },
        store_snapshot::{
            active_shares_allowed, inventory_share_scan_limit, observation_shares_allowed,
            parent_inventory_rows_allowed, ParentInventoryRows,
        },
    };

    assert_eq!(inventory_share_scan_limit(1), Some(129));
    assert_eq!(inventory_share_scan_limit(201), Some(25_929));
    assert_eq!(inventory_share_scan_limit(usize::MAX), None);
    assert_eq!(sandbox_fence_bounds(2), Some((258, 259, 328)));
    assert_eq!(sandbox_fence_bounds(201), Some((25_929, 25_930, 26_596)));
    assert_eq!(sandbox_fence_bounds(202), None);
    assert!(inventory_fence_count_allowed(201));
    assert!(!inventory_fence_count_allowed(202));
    assert!(sandbox_fence_shares_allowed(2, 258));
    assert!(!sandbox_fence_shares_allowed(2, 259));
    assert!(observation_shares_allowed(2, 257));
    assert!(!observation_shares_allowed(2, 258));
    assert!(active_shares_allowed(128));
    assert!(!active_shares_allowed(129));
    assert!(parent_inventory_rows_allowed(
        ParentInventoryRows::Ancestry,
        6
    ));
    assert!(!parent_inventory_rows_allowed(
        ParentInventoryRows::Ancestry,
        7
    ));
    assert!(parent_inventory_rows_allowed(
        ParentInventoryRows::Shares,
        129
    ));
    assert!(!parent_inventory_rows_allowed(
        ParentInventoryRows::Shares,
        130
    ));
}
