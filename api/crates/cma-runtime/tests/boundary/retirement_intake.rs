use cma_runtime::retirement_intake::*;

#[test]
fn retirement_intake_boundaries() {
    assert!(!inventory_width(200001));
    assert!(!inventory_counts([1,-1,9,0,1]));
    assert!(!inventory_geometry([4096,0,0,4]));
    assert_eq!(page_charge(0, 11, 10), None);
    assert_eq!(page_charge(usize::MAX, 1, usize::MAX), Some(None));
    assert_eq!(inventory_generation(7, 7), Some(7));
    assert_eq!(inventory_flag(0), Some(false));
    assert_eq!(inventory_flag(-1), None);
    assert!(!scope_inventory(-1, 0, 0, None));
    assert!(!auxiliary_generation(7, false, Some("h")));
    assert_eq!(active_revision(1), true);
    assert_eq!(active_revision(0), false);
    assert_eq!(inventory_width(200000), true);
    assert_eq!(inventory_width(-1), false);
    assert_eq!(inventory_header(16, 7, 7), true);
    assert_eq!(inventory_header(16, 6, 7), false);
    assert_eq!(inventory_counts([0,0,7,2,7]), true);
    assert_eq!(inventory_counts([1,0,4,1,5]), false);
    assert_eq!(inventory_geometry([4096,1,1,1]), true);
    assert_eq!(inventory_geometry([4096,3,4,5]), false);
    assert_eq!(inventory_key_width(65536), true);
    assert_eq!(inventory_key_width(65537), false);
    assert_eq!(inventory_full(64), true);
    assert_eq!(inventory_full(63), false);
    assert_eq!(inventory_source_bytes(2097152), true);
    assert_eq!(inventory_source_bytes(-1), false);
    assert_eq!(inventory_flag(1), Some(true));
    assert_eq!(inventory_flag(2), None);
    assert_eq!(page_charge(6, 4, 10), Some(Some(10usize)));
    assert_eq!(page_charge(6, 5, 10), Some(None));
    assert_eq!(inventory_generation(0, 7), Some(7u64));
    assert_eq!(inventory_generation(8, 7), None);
    assert_eq!(indexed_source_identity("x", "x", [0u8;8], [0u8;8]), true);
    assert_eq!(indexed_source_identity("x", "x", [0u8;8], [1u8;8]), false);
    assert_eq!(auxiliary_generation(1, true, Some("h")), true);
    assert_eq!(auxiliary_generation(0, true, Some("h")), false);
    assert_eq!(scope_inventory(0, 1, 0, None), true);
    assert_eq!(scope_inventory(0, 1, 1, None), false);
}
