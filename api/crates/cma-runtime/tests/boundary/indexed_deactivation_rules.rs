use cma_runtime::indexed_deactivation_rules::*;

#[test]
fn indexed_selection_contract() {
    let before = InventoryContext {
        store: b"store",
        generation: b"generation",
        sandbox: b"sandbox",
        home: b"home",
        roots: [b"state", b"home", b"transfer"],
        admission: b"fresh",
        accounting: &[1, 2, 3, 4, 5],
        geometry: &[4096, 2, 0, 16],
    };
    assert!(inventory_context_matches(before, before));
    let changed = InventoryContext { home: b"other", ..before };
    assert!(!immutable_inventory_context_matches(before, changed));
    let next = InventoryContext { accounting: &[2, 2, 3, 4, 5], ..before };
    assert!(immutable_inventory_context_matches(before, next));
    assert!(!inventory_context_matches(before, next));
    assert!(same_counters(&[1, 2], &[1, 2]));
    assert!(!same_counters(&[1, 2], &[2, 1]));
}
