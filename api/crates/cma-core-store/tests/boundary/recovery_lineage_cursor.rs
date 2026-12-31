use cma_core_store::agent_capacity_recovery::lineage_cursor::recovery_lineage_cursor_advances;

#[test]
fn cursor_matches_rust_string_order() {
    let keys = ["", "a", "ab", "ac", "z", "ä", "é", "漢", "😀", "😀a"];
    for current in keys {
        assert!(recovery_lineage_cursor_advances(None, current.as_bytes()));
        for previous in keys {
            assert_eq!(
                recovery_lineage_cursor_advances(Some(previous.as_bytes()), current.as_bytes()),
                previous < current
            );
        }
    }
}
