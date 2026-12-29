verus! {

pub open spec fn migration_entry_rule(
    entries: Seq<(&str, Option<&str>)>,
    requested: &str,
    result: Option<(usize, Option<&str>)>,
) -> bool {
    match result {
        Some((index, reference)) => index < entries.len()
            && entries[index as int].0@ == requested@
            && reference == entries[index as int].1
            && (forall |j: int| 0 <= j < index ==> (#[trigger] entries[j]).0@ != requested@),
        None => forall |j: int| 0 <= j < entries.len() ==> (#[trigger] entries[j]).0@ != requested@,
    }
}

}
