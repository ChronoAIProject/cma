use cma_runtime::ledger_connection_rules::{
    connection_journal, connection_pages, connection_pragma, connection_pragma_name,
    connection_pragma_order, connection_value_limit, sqlite_incremental, Pragma,
};

#[test]
fn connection_page_range_keeps_both_endpoints() {
    assert!(!connection_pages(15));
    assert!(connection_pages(16));
    assert!(connection_pages(2_147_483_647));
    assert!(!connection_pages(2_147_483_648));
}

#[test]
fn only_mode_two_is_incremental() {
    assert!(!sqlite_incremental(0));
    assert!(!sqlite_incremental(1));
    assert!(sqlite_incremental(2));
    assert!(!sqlite_incremental(3));
}

#[test]
fn journal_mode_requires_exact_delete_readback() {
    assert!(connection_journal(b"delete"));
    assert!(!connection_journal(b"DELETE"));
    assert!(!connection_journal(b"wal"));
}

#[test]
fn page_count_and_cache_keep_their_original_values() {
    assert!(connection_pragma(Pragma::PageCount, 512, 512));
    assert!(!connection_pragma(Pragma::PageCount, 513, 512));
    assert!(connection_pragma(Pragma::CacheSize, -2048, 512));
    assert!(!connection_pragma(Pragma::CacheSize, 2048, 512));
}

#[test]
fn pragma_query_name_matches_its_original_setting() {
    assert_eq!(
        connection_pragma_name(Pragma::TrustedSchema),
        "trusted_schema"
    );
    assert_eq!(connection_pragma_name(Pragma::PageCount), "max_page_count");
}

#[test]
fn pragma_readback_preserves_the_original_order() {
    assert_eq!(
        connection_pragma_order().map(connection_pragma_name),
        [
            "synchronous",
            "foreign_keys",
            "trusted_schema",
            "secure_delete",
            "page_size",
            "max_page_count",
            "cache_size",
            "temp_store",
            "busy_timeout",
        ]
    );
}

#[test]
fn sqlite_value_ceiling_has_exact_readback() {
    assert!(connection_value_limit(2_097_152));
    assert!(!connection_value_limit(2_097_151));
    assert!(!connection_value_limit(2_097_153));
}
