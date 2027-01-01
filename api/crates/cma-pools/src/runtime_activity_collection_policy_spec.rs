verus! {

pub open spec fn expected_collection(expected: Seq<&str>, name: &str) -> bool {
    exists |position: int| 0 <= position < expected.len() && (#[trigger] expected[position])@ == name@
}

pub open spec fn distinct_collections(left: ObservedCollectionIdentity<'_>, right: ObservedCollectionIdentity<'_>) -> bool {
    left.name@ != right.name@ && left.uuid != right.uuid
}

pub open spec fn distinct_collection_prefix(rows: Seq<ObservedCollectionIdentity<'_>>, index: int) -> bool {
    forall |previous: int| 0 <= previous < index ==>
        distinct_collections(#[trigger] rows[previous], rows[index])
}

pub open spec fn qualified_collection(expected: Seq<&str>, row: ObservedCollectionIdentity<'_>) -> bool {
    row.kind@ == "collection"@ && !row.read_only && expected_collection(expected, row.name)
}

pub open spec fn collection_inventory_is_complete(
    expected: Seq<&str>, rows: Seq<ObservedCollectionIdentity<'_>>,
) -> bool {
    &&& rows.len() == expected.len()
    &&& forall |position: int| 0 <= position < rows.len() ==>
        qualified_collection(expected, #[trigger] rows[position])
    &&& forall |position: int| 0 <= position < rows.len() ==> #[trigger] distinct_collection_prefix(rows, position)
}

pub open spec fn runtime_activity_collection_contains_rule(
    expected: &[&str], name: &str, found: bool,
) -> bool {
    found <==> expected_collection(expected@, name)
}

pub open spec fn runtime_activity_collection_distinct_rule(
    rows: &[ObservedCollectionIdentity<'_>], index: usize, distinct: bool,
) -> bool {
    distinct <==> (index < rows.len() && distinct_collection_prefix(rows@, index as int))
}

pub open spec fn runtime_activity_collection_inventory_rule(
    expected: &[&str], rows: &[ObservedCollectionIdentity<'_>], valid: bool,
) -> bool {
    valid <==> collection_inventory_is_complete(expected@, rows@)
}

}
