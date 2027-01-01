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

pub open spec fn joined_value_rule<T>(field: JoinedField<T>, value: Option<T>) -> bool {
    match field {
        JoinedField::Found(found) => value == Some(found),
        JoinedField::Missing => value is None,
        JoinedField::OtherType => value is None,
    }
}

/// The rows that were read. No answer means that the Sandbox has none.
pub open spec fn rows_read<R>(rows: Option<&[R]>) -> Seq<R> {
    match rows {
        Some(rows) => rows@,
        None => Seq::empty(),
    }
}

pub open spec fn page_slot_rule<S, W, T, A>(
    sandbox: Option<&S>, workspaces: Option<&[W]>, worktrees: Option<&[T]>, agents: Option<&[A]>, slot: Option<PageSlot<'_, S, W, T, A>>,
) -> bool {
    &&& (slot is None <==> sandbox is None)
    &&& (slot matches Some(slot) ==> {
        &&& sandbox == Some(slot.sandbox)
        &&& slot.workspaces@ =~= rows_read(workspaces)
        &&& slot.worktrees@ =~= rows_read(worktrees)
        &&& slot.agents@ =~= rows_read(agents)
    })
}

/// The first columns are stored and hold the text of the record.
pub open spec fn lineage_prefix(expected: Seq<&str>, stored: Seq<Option<&str>>, count: int) -> bool {
    forall|index: int| 0 <= index < count ==> (#[trigger] stored[index] matches Some(value) && value@ == expected[index]@)
}

pub open spec fn lineage_row_rule(
    expected: Seq<&str>, stored: Seq<Option<&str>>, revision: u64, stored_revision: Option<i64>, matches: bool,
) -> bool {
    matches <==> {
        &&& lineage_prefix(expected, stored, expected.len() as int)
        &&& stored_revision matches Some(value) && value as int == revision as int
    }
}

}
