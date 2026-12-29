verus! {

pub open spec fn field_text(field: Option<&str>) -> Option<Seq<char>> {
    match field {
        Some(value) => Some(value@),
        None => None,
    }
}

pub open spec fn same_audit_field(observed: Option<&str>, expected: Option<&str>) -> bool {
    field_text(observed) == field_text(expected)
}

pub open spec fn audit_replay_fields(
    observed: Seq<Option<&str>>, expected: Seq<Option<&str>>, result: bool,
) -> bool {
    result == (observed.len() == expected.len()
        && forall |i: int| 0 <= i < expected.len() ==> same_audit_field(observed[i], expected[i]))
}

}
