//! Bind closed SQLite connection options and their readback observations.

use crate::enforcement::exact_bytes;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_connection_rules_spec.rs");

// Rule — The configured database may use no fewer than 16 pages and must fit a signed SQLite page count.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == connection_pages_rule(pages),
))]
pub fn connection_pages(pages: u32) -> bool {
    pages >= 16 && pages <= i32::MAX as u32
}

// Rule — SQLite PRAGMA auto_vacuum reports INCREMENTAL as integer 2.
#[cfg_attr(verus_keep_ghost, verus_spec(incremental =>
    ensures incremental == sqlite_incremental_rule(observed),
))]
pub fn sqlite_incremental(observed: u32) -> bool {
    observed == 2
}

// Rule — SQLite must retain the configured DELETE journal mode.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == connection_journal_rule(observed@),
))]
pub fn connection_journal(observed: &[u8]) -> bool {
    exact_bytes(observed, b"delete")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Pragma {
    Synchronous,
    ForeignKeys,
    TrustedSchema,
    SecureDelete,
    PageSize,
    PageCount,
    CacheSize,
    TempStore,
    BusyTimeout,
}

// Rule — Each readback is compared with the exact configured SQLite value.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == connection_pragma_rule(pragma, observed, pages),
))]
pub fn connection_pragma(pragma: Pragma, observed: i64, pages: u32) -> bool {
    let expected = match pragma {
        Pragma::Synchronous => 3,
        Pragma::ForeignKeys | Pragma::SecureDelete => 1,
        Pragma::TrustedSchema => 0,
        Pragma::PageSize => 4096,
        Pragma::PageCount => i64::from(pages),
        Pragma::CacheSize => -2048,
        Pragma::TempStore => 2,
        Pragma::BusyTimeout => 250,
    };
    observed == expected
}

// Rule — Read known PRAGMA fields from the SQLite connection in the original order.
#[cfg_attr(verus_keep_ghost, verus_spec(order =>
    ensures connection_pragma_order_rule(order),
))]
pub fn connection_pragma_order() -> [Pragma; 9] {
    [
        Pragma::Synchronous,
        Pragma::ForeignKeys,
        Pragma::TrustedSchema,
        Pragma::SecureDelete,
        Pragma::PageSize,
        Pragma::PageCount,
        Pragma::CacheSize,
        Pragma::TempStore,
        Pragma::BusyTimeout,
    ]
}

// Rule — Select the actual SQLite readback field from the desired setting.
#[cfg_attr(verus_keep_ghost, verus_spec(name =>
    ensures connection_pragma_name_rule(pragma, name),
))]
pub fn connection_pragma_name(pragma: Pragma) -> &'static str {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("synchronous");
        reveal_strlit("foreign_keys");
        reveal_strlit("trusted_schema");
        reveal_strlit("secure_delete");
        reveal_strlit("page_size");
        reveal_strlit("max_page_count");
        reveal_strlit("cache_size");
        reveal_strlit("temp_store");
        reveal_strlit("busy_timeout");
    }
    match pragma {
        Pragma::Synchronous => "synchronous",
        Pragma::ForeignKeys => "foreign_keys",
        Pragma::TrustedSchema => "trusted_schema",
        Pragma::SecureDelete => "secure_delete",
        Pragma::PageSize => "page_size",
        Pragma::PageCount => "max_page_count",
        Pragma::CacheSize => "cache_size",
        Pragma::TempStore => "temp_store",
        Pragma::BusyTimeout => "busy_timeout",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_CONNECTION_VALUE_BYTES: i32 = 2_097_152;

// Rule — The SQLite value ceiling must be exactly the Runtime's configured capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures connection_value_limit_rule(observed, valid),
))]
pub fn connection_value_limit(observed: i32) -> bool {
    observed == MAX_CONNECTION_VALUE_BYTES
}
