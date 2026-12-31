verus! {

pub open spec fn exact_member(fields: &[&str], field: &str) -> bool {
    exists|i: int| 0 <= i < fields@.len() && #[trigger] fields@[i]@ == field@
}

pub open spec fn stage_kind_rule(
    stage: Option<&str>, indexes: &[&str], branches: &[&str], kind: StageKind,
) -> bool {
    let index = stage is Some && exact_member(indexes, stage->0);
    let branch = stage is None || stage is Some && exact_member(branches, stage->0);
    &&& (kind is Index) == index
    &&& (kind is Branch) == (!index && branch)
}

pub open spec fn leaf_verified_rule(matches: bool, has_children: bool, valid: bool) -> bool {
    valid == (matches && !has_children)
}

pub open spec fn index_name_rule(name: Option<&str>, expected: &str, matches: bool) -> bool {
    matches == (name is Some && (name->0)@ == expected@)
}

pub open spec fn field_allowed_rule(fields: &[&str], field: &str, allowed: bool) -> bool {
    allowed == exact_member(fields, field)
}

pub open spec fn direction_allowed_rule(direction: i64, allowed: bool) -> bool {
    allowed == (-1 <= direction <= 1 && direction != 0)
}

pub open spec fn public_label_byte(byte: u8) -> bool {
    (b'A' <= byte <= b'Z') || (b'0' <= byte <= b'9') || byte == b'_'
}

pub open spec fn label_allowed_rule(bytes: &[u8], allowed: bool) -> bool {
    allowed == (bytes@.len() <= 64
        && forall|i: int| 0 <= i < bytes@.len() ==> public_label_byte(#[trigger] bytes@[i]))
}

} // verus!
