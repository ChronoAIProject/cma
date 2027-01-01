verus! {

pub open spec fn permission_intent_code_rule(intent: PermissionIntent, code: u8) -> bool {
    code == match intent { PermissionIntent::Allow => 1u8, PermissionIntent::Deny => 2u8, PermissionIntent::Abort => 3u8 }
}

pub open spec fn permission_selected_rule(code: u8, selected: bool) -> bool {
    selected <==> code != 0
}

pub open spec fn permission_finish_scope_rule(active: bool, matching: Option<bool>, allowed: bool) -> bool {
    allowed <==> !active || matching == Some(true)
}

pub open spec fn permission_table_capacity_rule(entries: usize, limit: usize, available: bool) -> bool {
    available <==> entries != limit
}

pub open spec fn permission_choice_rank_view(code: u8, choice: PermissionChoice) -> Option<u8> {
    match (code, choice) {
        (1, PermissionChoice::AllowOnce) | (2, PermissionChoice::RejectOnce) => Some(0u8),
        (1, PermissionChoice::AllowAlways) | (2, PermissionChoice::RejectAlways) => Some(1u8),
        _ => None,
    }
}

pub open spec fn permission_choice_rank_rule(code: u8, choice: PermissionChoice, rank: Option<u8>) -> bool {
    rank == permission_choice_rank_view(code, choice)
}

pub open spec fn permission_choice_index_rule(code: u8, rows: Seq<PermissionChoice>, selected: Option<usize>) -> bool {
    match selected {
        None => forall |i: int| 0 <= i < rows.len() ==> permission_choice_rank_view(code, rows[i]) is None,
        Some(index) => index < rows.len() && permission_choice_rank_view(code, rows[index as int]) is Some
            && forall |i: int| 0 <= i < rows.len() && permission_choice_rank_view(code, rows[i]) is Some ==>
                permission_choice_rank_view(code, rows[index as int])->Some_0 < permission_choice_rank_view(code, rows[i])->Some_0
                || permission_choice_rank_view(code, rows[index as int])->Some_0 == permission_choice_rank_view(code, rows[i])->Some_0 && index <= i,
    }
}

pub open spec fn permission_call_bytes_rule(shape: PermissionCallShape, bytes: Option<usize>) -> bool {
    bytes == match shape {
        PermissionCallShape::Text(length) => if length <= 256 { Some(length) } else { None },
        PermissionCallShape::Number => Some(256usize),
        PermissionCallShape::Other => None,
    }
}

pub open spec fn permission_scope_matches_rule(retained: Seq<u8>, current: Seq<u8>, matches: bool) -> bool {
    matches <==> retained == current
}


pub open spec fn permission_table_bytes_rule(table: usize, slots: usize, slot: usize, total: Option<usize>) -> bool {
    let size = table as int + 128 + slots as int * slot as int;
    match total {
        Some(bytes) => bytes as int == size,
        None => size > usize::MAX as int,
    }
}

pub open spec fn permission_entry_base_view(entry: usize, id: usize, call: usize, slot: usize, count: nat) -> int {
    entry as int + 128 + id as int + call as int + count as int * slot as int
}

pub open spec fn permission_option_prefix(options: Seq<usize>, count: nat) -> int
    decreases count,
{
    if count == 0 {
        0
    } else {
        permission_option_prefix(options, (count - 1) as nat) + options[count as int - 1]
    }
}

pub proof fn permission_option_prefix_monotonic(options: Seq<usize>, from: nat, to: nat)
    requires from <= to <= options.len(),
    ensures permission_option_prefix(options, from) <= permission_option_prefix(options, to),
    decreases to - from,
{
    if from < to {
        permission_option_prefix_monotonic(options, from, (to - 1) as nat);
        assert(permission_option_prefix(options, to)
            == permission_option_prefix(options, (to - 1) as nat) + options[to as int - 1]);
    }
}

pub open spec fn permission_entry_bytes_rule(
    entry: usize,
    id: usize,
    call: usize,
    slot: usize,
    options: Seq<usize>,
    total: Option<usize>,
) -> bool {
    let size = permission_entry_base_view(entry, id, call, slot, options.len())
        + permission_option_prefix(options, options.len());
    match total {
        Some(bytes) => bytes as int == size,
        None => size > usize::MAX as int,
    }
}

}
