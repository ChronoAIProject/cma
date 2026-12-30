verus! {

pub open spec fn presence_probe_catalog_rule(names: &[&str], actual: &[&str], matches: bool) -> bool {
    let allowed = forall |i: int| #![trigger actual@[i]@]
        0 <= i < actual@.len() ==> exists |j: int| 0 <= j < names@.len()
            && #[trigger] names@[j]@ == actual@[i]@;
    matches == (names@.len() == actual@.len() && allowed)
}

pub open spec fn presence_probe_database_rule(first: &str, branch: &str, matches: bool) -> bool {
    matches == (first@ == branch@)
}

pub open spec fn presence_probe_row_rule(
    index: Option<i64>,
    field_count: usize,
    present: &[bool],
    result: Option<usize>,
) -> bool {
    let slot = index->0 as int;
    if index is Some && field_count == 1 && 0 <= slot < present@.len() && !present@[slot] {
        result == Some(slot as usize)
    } else {
        result is None
    }
}

} // verus!
