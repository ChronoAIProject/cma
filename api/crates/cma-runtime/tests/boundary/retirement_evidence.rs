use cma_runtime::retirement_evidence::*;

#[test]
fn retirement_evidence_boundaries() {
    assert!(!disappearance_pair(0, Some(0), None));
    assert!(!disappearance_pair(1, None, Some(1)));
    assert!(!purge_stamps(0, 0, 1));
    assert!(!purge_stamps(1, 2, 3));
    assert!(!purge_boot(Some("a"), Some("b")));
    assert!(!archive_row_room(usize::MAX, 8, 1, usize::MAX));
    assert!(!archive_row_room(0, 0, 0, 255));
    assert!(!bounded_sources(1, None));
    assert!(!bounded_sources(65, Some(0)));
    assert!(source_order((3,b"a",b"x"), (3,b"a",b"y")));
    assert!(!source_order((3,b"a",b"x"), (3,b"a",b"x")));
    assert!(source_order((3,b"z",b"z"), (4,b"a",b"a")));
    assert!(!source_order((3,b"b",b"a"), (3,b"a",b"z")));
    assert_eq!(bounded_receipt(4096), true);
    assert_eq!(bounded_receipt(4097), false);
    assert_eq!(purge_owner("purge_agent_slot","s","s"), true);
    assert_eq!(purge_owner("purge_agent_slot","s","t"), false);
    assert_eq!(purge_subject("s","s"), true);
    assert_eq!(purge_subject("s","s2"), false);
    assert_eq!(purge_stamps(4,4,4), true);
    assert_eq!(purge_stamps(4,4,3), false);
    assert_eq!(purge_terminal(1,1,1), true);
    assert_eq!(purge_terminal(1,0,1), false);
    assert_eq!(purge_boot(None, None), true);
    assert_eq!(purge_boot(None, Some("")), false);
    assert_eq!(bounded_sources(64, Some(2097152)), true);
    assert_eq!(bounded_sources(0, Some(0)), false);
    assert_eq!(source_order((3, b"a", b"x"), (4, b"a", b"x")), true);
    assert_eq!(source_order((4, b"a", b"x"), (3, b"a", b"x")), false);
    assert_eq!(raw_source_width(2097152), true);
    assert_eq!(raw_source_width(2097153), false);
    assert_eq!(legacy_row_width(8388608), true);
    assert_eq!(legacy_row_width(8388609), false);
    assert_eq!(archive_row_room(4, 8, 2, 270), true);
    assert_eq!(archive_row_room(4, 8, 2, 269), false);
    assert_eq!(compact_field_width(1398104), true);
    assert_eq!(compact_field_width(1398105), false);
    assert_eq!(decoded_field_width(1048576), true);
    assert_eq!(decoded_field_width(1048577), false);
    assert_eq!(disappearance_pair(4, Some(4), Some(4)), true);
    assert_eq!(disappearance_pair(4, Some(4), Some(5)), false);
}
