verus! {

pub open spec fn observation_single_query_match(keys: Seq<&str>, limit: int, requested: &str) -> bool {
    exists |index: int| 0 <= index < limit && (#[trigger] keys[index])@ == requested@
        && (forall |other: int| 0 <= other < limit && other != index ==> (#[trigger] keys[other])@ != requested@)
}

pub open spec fn observation_unique_query_prefix(
    keys: Seq<&str>, limit: int, requested: &str, selected: Option<usize>,
) -> bool {
    match selected {
        None => forall |index: int| 0 <= index < limit ==> (#[trigger] keys[index])@ != requested@,
        Some(index) => 0 <= index < limit && keys[index as int]@ == requested@
            && forall |other: int| 0 <= other < limit && other != index ==> (#[trigger] keys[other])@ != requested@,
    }
}

pub open spec fn observation_unique_query_index_rule(keys: Seq<&str>, requested: &str, selected: Option<usize>) -> bool {
    match selected {
        Some(_) => observation_unique_query_prefix(keys, keys.len() as int, requested, selected),
        None => !observation_single_query_match(keys, keys.len() as int, requested),
    }
}

}
