verus! {

pub open spec fn migration_entry_rule(
    ids: Seq<&str>,
    requested: &str,
    result: Option<usize>,
) -> bool {
    match result {
        Some(index) => index < ids.len()
            && ids[index as int]@ == requested@
            && (forall |j: int| 0 <= j < index ==> (#[trigger] ids[j])@ != requested@),
        None => forall |j: int| 0 <= j < ids.len() ==> (#[trigger] ids[j])@ != requested@,
    }
}

}
