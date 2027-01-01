use cma_types::resource_access::has_non_whitespace;
pub use checks::*;

verus! {

pub open spec fn projected_share(share: &ResourceGrantObservation, result: Share) -> bool {
    result.revision == share.revision && result.id_present == has_non_whitespace(share.id@)
}

pub open spec fn audit_share_facts(share: &ResourceGrantObservation, result: Share) -> bool {
    projected_share(share, result)
}

pub open spec fn audit_basis_facts(source: &ResourceAuthorizationBasis, result: Basis) -> bool {
    use ResourceAuthorizationBasis as Source;
    match (source, result) {
        (Source::PersonalOwner | Source::GlobalOperator, Basis::Independent) => true,
        (Source::ExternalBinding { binding_id, generation: stored }, Basis::Binding { id_present, generation }) =>
            id_present == has_non_whitespace(binding_id@) && generation == *stored,
        (Source::ShareRecipient { subject, share: stored }, Basis::Recipient { subject_present, share }) =>
            subject_present == has_non_whitespace(subject.0@) && projected_share(stored, share),
        (
            Source::Organization { issuer, organization, observed_at, expires_at, share: stored, .. },
            Basis::Organization { issuer_present, organization_present, start, end, share },
        ) => {
            &&& issuer_present == has_non_whitespace(issuer@)
            &&& organization_present == has_non_whitespace(organization.0@)
            &&& cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(observed_at@), start)
            &&& cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(expires_at@), end)
            &&& match (stored, share) {
                (None, None) => true,
                (Some(grant), Some(projected)) => projected_share(grant, projected),
                _ => false,
            }
        },
        _ => false,
    }
}

pub open spec fn audit_observation_facts(
    observation: &ResourceAuthorityObservation,
    requested: ResourceCapability,
    result: Observation,
) -> bool {
    &&& result.has_capabilities == (observation.capabilities@.len() > 0)
    &&& result.grants_requested_capability == observation.capabilities@.contains(requested)
    &&& audit_basis_facts(&observation.basis, result.basis)
}

/// Structural admission concerns the two recorded times independently.
pub open spec fn audit_has_header(audit: &ResourceAuthorizationAudit) -> bool {
    &&& audit.sandbox_id.0@.len() > 0
    &&& !cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(audit.sandbox_created_at@), None)
    &&& !cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(audit.captured_at@), None)
    &&& audit.policy_revision <= i64::MAX
    &&& 1 <= audit.observations@.len() <= MAX_ACTIVE_RESOURCE_SHARES as int + 2
}

pub open spec fn audit_evidence_at(
    audit: &ResourceAuthorizationAudit, index: int, max_age: u64,
) -> bool {
    exists |facts: Observation|
        #[trigger] audit_observation_facts(&audit.observations@[index], audit.capability, facts)
        && audit_observation(&facts, audit.policy_revision, max_age, true)
}

pub open spec fn audit_has_evidence(audit: &ResourceAuthorizationAudit, max_age: u64) -> bool {
    &&& forall |index: int| 0 <= index < audit.observations@.len()
        ==> #[trigger] audit_evidence_at(audit, index, max_age)
    &&& exists |index: int| 0 <= index < audit.observations@.len()
        && (#[trigger] audit.observations@[index]).capabilities@.contains(audit.capability)
}

pub open spec fn audit_validation(
    audit: &ResourceAuthorizationAudit, max_age: u64, result: Result<(), InvalidResourceAudit>,
) -> bool {
    (result is Ok) <==> audit_has_header(audit) && audit_has_evidence(audit, max_age)
}

proof fn audit_timestamp_has_one_answer(text: Seq<char>, first: Option<u64>, second: Option<u64>)
    requires
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(text), first),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(text), second),
    ensures first == second,
{}

proof fn audit_projection_has_one_answer(
    source: &ResourceAuthorityObservation, capability: ResourceCapability,
    first: Observation, second: Observation,
)
    requires audit_observation_facts(source, capability, first),
        audit_observation_facts(source, capability, second),
    ensures first == second,
{
    match (&source.basis, &first.basis, &second.basis) {
        (
            ResourceAuthorizationBasis::Organization { observed_at, expires_at, .. },
            Basis::Organization { start: first_start, end: first_end, .. },
            Basis::Organization { start: second_start, end: second_end, .. },
        ) => {
            audit_timestamp_has_one_answer(observed_at@, *first_start, *second_start);
            audit_timestamp_has_one_answer(expires_at@, *first_end, *second_end);
        }
        _ => {}
    }
}

proof fn audit_projected_answer(
    audit: &ResourceAuthorizationAudit, observations: Seq<Observation>, max_age: u64, valid: bool,
)
    requires
        observations.len() == audit.observations@.len(),
        forall |i: int| 0 <= i < observations.len() ==> #[trigger] audit_observation_facts(
            &audit.observations@[i], audit.capability, observations[i],
        ),
        audit_observations(observations, audit.policy_revision, max_age, valid),
    ensures valid == audit_has_evidence(audit, max_age),
{
    assert forall |i: int| 0 <= i < observations.len() implies
        #[trigger] audit_evidence_at(audit, i, max_age)
        == audit_observation(&observations[i], audit.policy_revision, max_age, true) by {
        let source = &audit.observations@[i];
        let actual = observations[i];
        assert(audit_observation_facts(source, audit.capability, actual));
        if audit_evidence_at(audit, i, max_age) {
            let witness = choose |facts: Observation|
                #[trigger] audit_observation_facts(source, audit.capability, facts)
                && audit_observation(&facts, audit.policy_revision, max_age, true);
            audit_projection_has_one_answer(source, audit.capability, actual, witness);
        } else if audit_observation(&actual, audit.policy_revision, max_age, true) {
            assert(audit_evidence_at(audit, i, max_age));
        }
    }
    assert forall |i: int| 0 <= i < observations.len() implies
        (#[trigger] observations[i]).grants_requested_capability
        == audit.observations@[i].capabilities@.contains(audit.capability) by {
        assert(audit_observation_facts(&audit.observations@[i], audit.capability, observations[i]));
    }
    let valid_records = forall |i: int| 0 <= i < observations.len()
        ==> audit_observation(&observations[i], audit.policy_revision, max_age, true);
    let grants = exists |i: int| 0 <= i < observations.len()
        && (#[trigger] observations[i]).grants_requested_capability;
    assert(valid == (valid_records && grants));
    if valid {
        assert forall |i: int| 0 <= i < audit.observations@.len() implies
            #[trigger] audit_evidence_at(audit, i, max_age) by {
            assert(audit_observation(&observations[i], audit.policy_revision, max_age, true));
        }
        let i = choose |i: int| 0 <= i < observations.len()
            && (#[trigger] observations[i]).grants_requested_capability;
        assert(audit.observations@[i].capabilities@.contains(audit.capability));
    }
    if audit_has_evidence(audit, max_age) {
        assert forall |i: int| 0 <= i < observations.len() implies
            audit_observation(&observations[i], audit.policy_revision, max_age, true) by {
            assert(audit_evidence_at(audit, i, max_age));
        }
        let i = choose |i: int| 0 <= i < audit.observations@.len()
            && (#[trigger] audit.observations@[i]).capabilities@.contains(audit.capability);
        assert(observations[i].grants_requested_capability);
    }
}

}
