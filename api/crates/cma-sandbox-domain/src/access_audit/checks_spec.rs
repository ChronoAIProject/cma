verus! {

pub open spec fn audit_header(header: Header, max_shares: usize, out: bool) -> bool {
    let structural = header.sandbox_present && header.created is Some && header.captured is Some;
    let stored_revision = 0 <= header.revision <= i64::MAX;
    let list_bound = 1 <= header.observations <= max_shares as int + 2;
    out <==> structural && stored_revision && list_bound
}

pub open spec fn audit_share(share: &Share, revision: u64, out: bool) -> bool {
    out <==> share.id_present && 1 <= share.revision <= revision
}

pub open spec fn audit_interval(start: Option<u64>, end: Option<u64>, max_age: u64, out: bool) -> bool {
    out <==> start is Some && end is Some
        && start->Some_0 <= end->Some_0 <= start->Some_0 as int + max_age
}

pub open spec fn audit_observation(observation: &Observation, revision: u64, max_age: u64, out: bool) -> bool {
    let evidence = match &observation.basis {
        Basis::Independent => true,
        Basis::Binding { id_present, generation } =>
            *id_present && 1 <= *generation <= i64::MAX,
        Basis::Recipient { subject_present, share } =>
            *subject_present && audit_share(share, revision, true),
        Basis::Organization {
            issuer_present, organization_present, start, end, share,
        } => *issuer_present && *organization_present
            && audit_interval(*start, *end, max_age, true)
            && (share is Some ==> audit_share(&share->Some_0, revision, true)),
    };
    out <==> observation.has_capabilities && evidence
}

pub open spec fn audit_observations(observations: Seq<Observation>, revision: u64, max_age: u64, out: bool) -> bool {
    let valid = forall |i: int| 0 <= i < observations.len()
        ==> audit_observation(&observations[i], revision, max_age, true);
    let grants = exists |i: int| 0 <= i < observations.len()
        && (#[trigger] observations[i]).grants_requested_capability;
    out <==> valid && grants
}

}
