verus! {

pub open spec fn same_version(declared: u64, observed: Option<i64>) -> bool {
    exists |value: i64| observed == Some(value) && value as int == declared as int
}

pub open spec fn index_check_rule(
    identity: bool, revision: u64, generation: u64, observed_revision: Option<i64>,
    observed_generation: Option<i64>, pending: bool, observed_pending: Option<bool>, result: IndexCheck,
) -> bool {
    let revision_agrees = same_version(revision, observed_revision);
    let generation_agrees = same_version(generation, observed_generation);
    let range_refusal = identity && (revision > i64::MAX
        || revision_agrees && generation > i64::MAX);
    let accepted = identity && revision_agrees && generation_agrees && observed_pending == Some(pending);
    &&& (result == IndexCheck::VersionOutOfRange) == range_refusal
    &&& (result == IndexCheck::Match) == accepted
}

}
