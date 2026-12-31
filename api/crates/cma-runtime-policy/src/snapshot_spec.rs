verus! {

pub open spec fn digest_view_rule(digest: &String, view: &str) -> bool {
    digest@ == view@
}

pub open spec fn current_version_rule<E>(
    epoch: E, revision: Revision, defaults_hash: String, version: &CurrentVersion<E>,
) -> bool {
    &&& version.epoch == epoch
    &&& version.revision == revision
    &&& version.document_schema_version == 1
    &&& version.registry_version == 1
    &&& version.defaults_hash == defaults_hash
}


pub closed spec fn revision_number_value(revision: Revision) -> i64 {
    revision.0
}

pub open spec fn construct_revision(value: i64, result: Option<Revision>) -> bool {
    (result is Some) == (value >= 0)
        && (result is Some ==> revision_number_value(result->Some_0) == value)
}

pub open spec fn advance_revision(revision: Revision, result: Option<Revision>) -> bool {
    let previous = revision_number_value(revision);
    (result is None) == (previous == i64::MAX)
        && (result is Some ==> revision_number_value(result->Some_0) as int == previous as int + 1)
}

}
