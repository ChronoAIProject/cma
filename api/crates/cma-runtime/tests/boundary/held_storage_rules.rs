use cma_runtime::held_storage_rules::*;

#[test]
fn held_metadata_contract() {
    assert!(same_held_file((1, 9), (1, 9)));
    assert!(!same_held_file((1, 9), (2, 9)));
    assert!(!same_held_file((1, 9), (1, 2)));
}
