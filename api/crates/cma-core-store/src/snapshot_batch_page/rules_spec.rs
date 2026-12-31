verus! {

pub open spec fn page_envelope_rule(tag: &str, result: PageEnvelope) -> bool {
    &&& (result is Sandbox <==> tag@ == "sandbox"@)
    &&& (result matches PageEnvelope::Child(child) ==>
        crate::snapshot_batched_children::rules::child_envelope_rule(tag, child))
}

pub open spec fn union_batch_size_rule(count: usize, result: Option<u32>) -> bool {
    let batch = count as int * 16 + 64;
    &&& (result is Some <==> batch <= u32::MAX)
    &&& (result matches Some(size) ==> size as int == batch)
}

pub open spec fn inventory_window_rule(
    limit: u16, maximum: u16, result: Option<InventoryPageWindow>,
) -> bool {
    &&& (result is Some <==> 1 <= limit <= maximum)
    &&& (result matches Some(window) ==> (
        window.query_limit as int - limit as int == 1
        && window.cursor_batch as int - limit as int == 2
    ))
}

pub open spec fn inventory_continuation_rule(rows: usize, limit: u16, result: bool) -> bool {
    result <==> rows as int - limit as int >= 1
}

pub open spec fn bson_size_fallback_rule(command_code: Option<i32>, result: bool) -> bool {
    result <==> (command_code == Some(4568) || command_code == Some(10334) || command_code == Some(17419))
}

pub open spec fn children_read_rule(parents: usize, read: bool) -> bool {
    !read <==> parents == 0
}
}
