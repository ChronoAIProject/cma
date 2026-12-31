use crate::enforcement::same_bytes;

verus! {

pub open spec fn connection_pages_rule(pages: u32) -> bool {
    16 <= pages <= 2_147_483_647
}

pub open spec fn sqlite_incremental_rule(observed: u32) -> bool {
    observed == 2
}

pub open spec fn connection_journal_rule(observed: Seq<u8>) -> bool {
    same_bytes(observed, b"delete"@)
}

pub open spec fn connection_pragma_rule(pragma: Pragma, observed: i64, pages: u32) -> bool {
    &&& (pragma is Synchronous ==> observed == 3)
    &&& (pragma is ForeignKeys || pragma is SecureDelete ==> observed == 1)
    &&& (pragma is TrustedSchema ==> observed == 0)
    &&& (pragma is PageSize ==> observed == 4096)
    &&& (pragma is PageCount ==> observed == pages as i64)
    &&& (pragma is CacheSize ==> observed == -2048)
    &&& (pragma is TempStore ==> observed == 2)
    &&& (pragma is BusyTimeout ==> observed == 250)
}

pub open spec fn connection_pragma_order_rule(order: [Pragma; 9]) -> bool {
    &&& order@[0] is Synchronous
    &&& order@[1] is ForeignKeys
    &&& order@[2] is TrustedSchema
    &&& order@[3] is SecureDelete
    &&& order@[4] is PageSize
    &&& order@[5] is PageCount
    &&& order@[6] is CacheSize
    &&& order@[7] is TempStore
    &&& order@[8] is BusyTimeout
}

pub open spec fn connection_pragma_name_rule(pragma: Pragma, name: &str) -> bool {
    &&& (pragma is Synchronous ==> name@ =~= "synchronous"@)
    &&& (pragma is ForeignKeys ==> name@ =~= "foreign_keys"@)
    &&& (pragma is TrustedSchema ==> name@ =~= "trusted_schema"@)
    &&& (pragma is SecureDelete ==> name@ =~= "secure_delete"@)
    &&& (pragma is PageSize ==> name@ =~= "page_size"@)
    &&& (pragma is PageCount ==> name@ =~= "max_page_count"@)
    &&& (pragma is CacheSize ==> name@ =~= "cache_size"@)
    &&& (pragma is TempStore ==> name@ =~= "temp_store"@)
    &&& (pragma is BusyTimeout ==> name@ =~= "busy_timeout"@)
}

pub open spec fn connection_value_limit_rule(observed: i32, valid: bool) -> bool {
    valid <==> observed == 2_097_152
}

pub open spec fn connection_write_rule(pages: u32, plan: [(&str, PragmaValue); 9]) -> bool {
    &&& plan@[0] == ("synchronous", PragmaValue::Text("EXTRA"))
    &&& plan@[1] == ("page_size", PragmaValue::Integer(4096))
    &&& plan@[2] == ("journal_mode", PragmaValue::Text("DELETE"))
    &&& plan@[3] == ("foreign_keys", PragmaValue::Flag(true))
    &&& plan@[4] == ("trusted_schema", PragmaValue::Flag(false))
    &&& plan@[5] == ("secure_delete", PragmaValue::Flag(true))
    &&& plan@[6] == ("max_page_count", PragmaValue::Integer(pages as i64))
    &&& plan@[7] == ("cache_size", PragmaValue::Integer(-2048i64))
    &&& plan@[8] == ("temp_store", PragmaValue::Text("MEMORY"))
}

pub open spec fn connection_limits_rule(limits: ConnectionLimits) -> bool {
    (limits.busy_timeout_ms, limits.value_bytes, limits.sql_bytes, limits.variable_count)
        == (250u64, 2_097_152i32, 65_536i32, 128i32)
}

}
