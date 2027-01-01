use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn projection_read_identity_rule(
    head: ProjectionHead<'_>, stored: StoredProjection<'_>, result: ProjectionRead,
) -> bool {
    let observed = stored.head;
    let same_source = (observed.agent@, observed.incarnation@) == (head.agent@, head.incarnation@);
    let exact = stored.format == 1
        && (observed.evidence_generation@, observed.last, observed.revision)
            == (head.evidence_generation@, head.last, head.revision)
        && stored.record_through as int == head.last as int;
    match result {
        ProjectionRead::Foreign => !same_source,
        ProjectionRead::Inconsistent { through, expected } =>
            same_source && !exact && (through, expected) == (observed.last, head.last),
        ProjectionRead::Current { through, expected } =>
            same_source && exact && (through, expected) == (observed.last, head.last),
    }
}

}
