use cma_core_store::{
    snapshot_batch_page::rules::{
        children_are_read, inventory_has_next, inventory_window, page_envelope, union_batch_size,
        uses_bson_size_fallback, InventoryPageWindow, PageEnvelope,
    },
    snapshot_batched_children::rules::ChildEnvelope,
};

#[test]
fn joined_hierarchy_page_keeps_bounds_and_fallback() {
    assert!(!children_are_read(0));
    assert!(children_are_read(1));
    assert_eq!(page_envelope("sandbox"), PageEnvelope::Sandbox);
    assert_eq!(
        page_envelope("oversized"),
        PageEnvelope::Child(ChildEnvelope::Oversized)
    );
    assert_eq!(
        page_envelope("Sandbox"),
        PageEnvelope::Child(ChildEnvelope::Unknown)
    );
    assert_eq!(union_batch_size(200), Some(3_264));
    assert_eq!(union_batch_size(268_435_451), Some(4_294_967_280));
    assert_eq!(union_batch_size(268_435_452), None);
    assert_eq!(inventory_window(0, 200), None);
    assert_eq!(inventory_window(201, 200), None);
    assert_eq!(
        inventory_window(200, 200),
        Some(InventoryPageWindow {
            query_limit: 201,
            cursor_batch: 202
        })
    );
    assert!(!inventory_has_next(200, 200));
    assert!(inventory_has_next(201, 200));
    assert!(!uses_bson_size_fallback(None));
    assert!(!uses_bson_size_fallback(Some(10335)));
    for code in [4568, 10334, 17419] {
        assert!(uses_bson_size_fallback(Some(code)));
    }
}
