use crate::rules::census_has_namespace;

verus! {

pub open spec fn archive_collection_census_rule(
    observed: Seq<&str>, expected: Seq<&str>, matches: bool,
) -> bool {
    matches == (
        observed.len() == expected.len()
        && (forall |i: int, j: int| 0 <= i < j < observed.len()
            ==> observed[i]@ != observed[j]@)
        && (forall |i: int| 0 <= i < expected.len()
            ==> census_has_namespace(observed, expected[i]))
    )
}

}
