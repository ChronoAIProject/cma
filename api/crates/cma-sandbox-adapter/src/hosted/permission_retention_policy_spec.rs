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

pub open spec fn permission_option_lengths_rule(count: usize, rows: Seq<usize>, allowed: bool) -> bool {
    allowed <==> rows.len() == count <= 64 && forall |i: int| 0 <= i < rows.len() ==> rows[i] <= 256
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

}
