verus! {

pub open spec fn projection_text_prefix(
    expected: Seq<&str>, observed: Seq<Option<&str>>, count: int,
) -> bool {
    forall|index: int| 0 <= index < count ==> (
        #[trigger] observed[index] matches Some(value) && value@ == expected[index]@
    )
}

pub open spec fn projection_text_rule(
    expected: Seq<&str>, observed: Seq<Option<&str>>, result: bool,
) -> bool {
    result <==> projection_text_prefix(expected, observed, 6)
}

pub open spec fn projection_revision_rule(revision: u64, stored: Option<i64>, result: bool) -> bool {
    result <==> (stored matches Some(value) && value as int == revision as int)
}

pub open spec fn projected_agent_rule(row: ProjectedRow<'_>, result: bool) -> bool {
    result <==> {
        &&& projection_revision_rule(row.revision, row.stored_revision, true)
        &&& projection_text_rule(row.expected@, row.observed@, true)
        &&& (row.incarnation matches Some(identity) ==> identity.0@ == identity.1@)
    }
}

}
