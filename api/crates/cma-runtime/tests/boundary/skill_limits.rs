use cma_runtime::skill_limits::*;

#[test]
fn skill_limits_boundaries() {
    assert_eq!(retention_charge(1), 4097u64);
    assert_eq!(retention_charge(u64::MAX), u64::MAX);
    assert_eq!(retention_slot(0), Some(1));
    assert_eq!(retention_slot(30), Some(31));
    assert_eq!(retention_slot(31), None);
    assert_eq!(retention_slot(32), None);
    assert_eq!(retention_slot(usize::MAX), None);
    assert_eq!(retention_capacity(536870912), true);
    assert_eq!(retention_capacity(536870913), false);
    assert_eq!(retention_node(16383, 128), Some(16384usize));
    assert_eq!(retention_node(16384, 0), None);
    assert_eq!(retention_entry(false, true, false), Some(false));
    assert_eq!(retention_entry(false, true, true), None);
    assert_eq!(retention_sum(536870911, 1), Some(536870912u64));
    assert_eq!(retention_sum(u64::MAX, 1), None);
    assert_eq!(archive_source(true, 1), true);
    assert_eq!(archive_source(true, 2), false);
    assert_eq!(archive_mode(0o4755), 0o755u32);
    assert_eq!(archive_mode(0o7000), 0u32);
    assert_eq!(snapshot_entry(8191), Some(8192usize));
    assert_eq!(snapshot_entry(8192), None);
    assert_eq!(snapshot_kind(0o40755, 0o170000, 0o40000, 0o100000), Some(true));
    assert_eq!(snapshot_kind(0o120777, 0o170000, 0o40000, 0o100000), None);
    assert_eq!(snapshot_bytes(268435455, 1), Some(268435456u64));
    assert_eq!(snapshot_bytes(1, u64::MAX), None);
    assert_eq!(digest_chunk(65537), 65536usize);
    assert_eq!(digest_chunk(1), 1usize);
    assert_eq!(digest_progress(8, 8), Some(0u64));
    assert_eq!(digest_progress(9, 0), None);
    assert_eq!(copy_fallback(Some(18), 18), true);
    assert_eq!(copy_fallback(None, 18), false);
    assert_eq!(linked_content(1), true);
    assert_eq!(linked_content(2), false);
}
