use cma_core_store::delete_publication::offline_path::offline_delete_slot;

#[test]
fn offline_delete_rejects_non_component_slots() {
    for slot in ["", ".", "..", "/", "/agt-a", "agt/a", "agt-a/"] {
        assert!(!offline_delete_slot(slot.as_bytes()), "{slot:?}");
    }
    for slot in ["agt-a", "...", "agt.é", "agt-／"] {
        assert!(offline_delete_slot(slot.as_bytes()), "{slot:?}");
    }
}
