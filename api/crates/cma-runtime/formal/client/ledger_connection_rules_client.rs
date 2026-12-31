use cma_runtime::ledger_connection_rules::{
    connection_journal, connection_pages, connection_pragma, connection_pragma_name,
    connection_pragma_order, connection_value_limit, connection_write_plan,
    connection_limits, sqlite_incremental, Pragma, PragmaValue,
};
use vstd::prelude::*;

verus! {

pub fn check_connection_pages() {
    let small = connection_pages(15);
    let lower = connection_pages(16);
    let upper = connection_pages(2_147_483_647);
    let large = connection_pages(2_147_483_648);
    assert(!small && lower && upper && !large); // checks connection_pages_rule with ledger_connection_rules_client::check_connection_pages in ledger_connection_rules::connection_page_range_keeps_both_endpoints
}

pub fn check_sqlite_incremental() {
    let disabled = sqlite_incremental(0);
    let full = sqlite_incremental(1);
    let incremental = sqlite_incremental(2);
    assert(!disabled && !full && incremental); // checks sqlite_incremental_rule with ledger_connection_rules_client::check_sqlite_incremental in ledger_connection_rules::only_mode_two_is_incremental
}

pub fn check_connection_journal() {
    let original = connection_journal(b"delete");
    let different = connection_journal(b"wal");
    assert(original && !different); // checks connection_journal_rule with ledger_connection_rules_client::check_connection_journal in ledger_connection_rules::journal_mode_requires_exact_delete_readback
}

pub fn check_connection_pragma() {
    let page_count = connection_pragma(Pragma::PageCount, 512, 512);
    let different = connection_pragma(Pragma::PageCount, 513, 512);
    let cache = connection_pragma(Pragma::CacheSize, -2048, 512);
    assert(page_count && !different && cache); // checks connection_pragma_rule with ledger_connection_rules_client::check_connection_pragma in ledger_connection_rules::page_count_and_cache_keep_their_original_values
}

pub fn check_connection_pragma_name() {
    let name = connection_pragma_name(Pragma::TrustedSchema);
    proof! { reveal_strlit("trusted_schema"); }
    assert(name@ =~= "trusted_schema"@); // checks connection_pragma_name_rule with ledger_connection_rules_client::check_connection_pragma_name in ledger_connection_rules::pragma_query_name_matches_its_original_setting
}

pub fn check_connection_pragma_order() {
    let order = connection_pragma_order();
    assert(order@[0] is Synchronous && order@[1] is ForeignKeys && order@[2] is TrustedSchema && order@[8] is BusyTimeout); // checks connection_pragma_order_rule with ledger_connection_rules_client::check_connection_pragma_order in ledger_connection_rules::pragma_readback_preserves_the_original_order
}

pub fn check_connection_value_limit() {
    let original = connection_value_limit(2_097_152);
    let different = connection_value_limit(2_097_151);
    assert(original && !different); // checks connection_value_limit_rule with ledger_connection_rules_client::check_connection_value_limit in ledger_connection_rules::sqlite_value_ceiling_has_exact_readback
}

pub fn check_connection_write() {
    let plan = connection_write_plan(321);
    assert(plan@[0] == ("synchronous", PragmaValue::Text("EXTRA")) && plan@[4] == ("trusted_schema", PragmaValue::Flag(false)) && plan@[6] == ("max_page_count", PragmaValue::Integer(321))); // checks connection_write_rule with ledger_connection_rules_client::check_connection_write in ledger_connection_rules::connection_configures_original_pragma_order_and_values
}

pub fn check_connection_limits() {
    let limits = connection_limits();
    assert(limits.busy_timeout_ms == 250 && limits.value_bytes == 2_097_152 && limits.sql_bytes == 65_536 && limits.variable_count == 128); // checks connection_limits_rule with ledger_connection_rules_client::check_connection_limits in ledger_connection_rules::connection_applies_exact_wait_and_sqlite_limits
}

}
