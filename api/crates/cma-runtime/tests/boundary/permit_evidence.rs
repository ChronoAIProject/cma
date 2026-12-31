use cma_runtime::permit_evidence::*;

#[test]
fn permit_evidence_boundaries() {
    assert_eq!(scope_equal((3, "w", "s"), (3, "w", "s")), true);
    assert_eq!(scope_equal((3, "w", "s"), (3, "v", "s")), false);
    assert_eq!(permit_open("open_agent_complete", "o", "o", 7, 7, (3,"w","a"), (3,"w","a")), true);
    assert_eq!(permit_open("open_agent_complete", "o", "o", 7, 7, (3,"w","a"), (3,"w","b")), false);
    assert_eq!(removal_barrier(Some("w"), "w", "remove_workspace", 1, true, [17, 33]), Some(17i64));
    assert_eq!(removal_barrier(Some("w"), "w", "remove_workspace", 1, false, [17, 33]), None);
    assert_eq!(permit_generation([0u8; 8], [0u8; 8]), true);
    assert_eq!(permit_generation([1u8; 8], [0u8; 8]), false);
    assert_eq!(permit_current(8, 8), true);
    assert_eq!(permit_current(8, 9), false);
    assert_eq!(permit_store(b"x", b"x"), true);
    assert_eq!(permit_store(b"x", b"xy"), false);
    assert_eq!(permit_parents([1,2], [1,2]), true);
    assert_eq!(permit_parents([1,2], [1,3]), false);
    assert_eq!(trash_history("remove_workspace"), true);
    assert_eq!(trash_history("remove_agent"), false);
    assert_eq!(process_generation(true, 7), 7u64);
    assert_eq!(process_generation(false, 7), 0u64);
    assert_eq!(process_filter(65536), true);
    assert_eq!(process_filter(65537), false);
    assert_eq!(prepared_fence(1), true);
    assert_eq!(prepared_fence(0), false);
    assert_eq!(prepared_state(2, Some("b"), "b"), true);
    assert_eq!(prepared_state(2, None, "b"), false);
    assert_eq!(prepared_latest(Some("o"), "o"), true);
    assert_eq!(prepared_latest(Some("a"), "o"), false);
    assert_eq!(prepared_epoch(2, Some("b"), "b", [1,2], [1,2], b"g", b"g", Some("o"), "o"), true);
    assert_eq!(prepared_epoch(2, Some("b"), "b", [1,2], [1,2], b"", b"g", Some("o"), "o"), false);
}
