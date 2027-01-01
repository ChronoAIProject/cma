use cma_sandbox_domain::access_audit::{
    valid_header, valid_interval, valid_observation, valid_observations, valid_share, Basis,
    Header, Observation, Share,
};

verus! {

pub fn check_audit_header() {
    let last = valid_header(Header {
        sandbox_present: true,
        created: Some(500),
        captured: Some(0),
        revision: i64::MAX as u64,
        observations: 130,
    }, 128);
    assert(last); // checks audit_header with check_audit_header in authorization_audit_fields_and_refusals
    let over = valid_header(Header {
        sandbox_present: true,
        created: Some(500),
        captured: Some(0),
        revision: 0,
        observations: 131,
    }, 128);
    assert(!over);
}

pub fn check_audit_share() {
    let last = valid_share(&Share { id_present: true, revision: 11 }, 11);
    assert(last); // checks audit_share with check_audit_share in authorization_audit_basis_checks_retained_evidence
    let next = valid_share(&Share { id_present: true, revision: 12 }, 11);
    assert(!next);
    let no_revision = valid_share(&Share { id_present: true, revision: 0 }, 11);
    assert(!no_revision);
}

pub fn check_audit_interval() {
    let last = valid_interval(Some(100), Some(160), 60);
    assert(last); // checks audit_interval with check_audit_interval in authorization_audit_basis_checks_retained_evidence
    let next = valid_interval(Some(100), Some(161), 60);
    assert(!next);
    let reversed = valid_interval(Some(100), Some(99), 60);
    assert(!reversed);
}

pub fn check_audit_observation() {
    let missing_subject = valid_observation(&Observation {
        has_capabilities: true,
        grants_requested_capability: true,
        basis: Basis::Recipient { subject_present: false, share: Share { id_present: true, revision: 7 } },
    }, 7, 60);
    assert(!missing_subject); // checks audit_observation with check_audit_observation in authorization_audit_basis_checks_retained_evidence
    let wrong_generation = valid_observation(&Observation {
        has_capabilities: true,
        grants_requested_capability: true,
        basis: Basis::Binding { id_present: true, generation: 0 },
    }, 7, 60);
    assert(!wrong_generation);
}

pub fn check_audit_observations() {
    let no_grant = valid_observations(&[Observation {
        has_capabilities: true,
        grants_requested_capability: false,
        basis: Basis::Independent,
    }], 0, 60);
    assert(!no_grant); // checks audit_observations with check_audit_observations in authorization_audit_fields_and_refusals
    let grant = valid_observations(&[Observation {
        has_capabilities: true,
        grants_requested_capability: true,
        basis: Basis::Independent,
    }], 0, 60);
    assert(grant);
}

}

use cma_sandbox_domain::access_audit::{
    audit_evidence_at, audit_has_evidence, audit_has_header, audit_observation,
    audit_observation_facts, observation_facts, share_facts, InvalidResourceAudit,
    ResourceAuthorizationAudit,
};
use cma_types::resource_access::{
    ResourceActor, ResourceAuthorityObservation, ResourceAuthorizationBasis, ResourceCapability,
    ResourceGrantObservation, ResourceOwner, ResourceSelector, ResourceTarget, ShareMode,
};
use cma_types::{SandboxId, SubjectId};

verus! {

pub fn check_audit_validation(audit: &ResourceAuthorizationAudit) {
    let answer = audit.validate_retained(60);
    assert(answer is Ok ==> 1 <= audit.observations@.len() <= 130);
    assert(answer is Ok ==> exists |index: int| 0 <= index < audit.observations@.len()
        && (#[trigger] audit.observations@[index]).capabilities@.contains(audit.capability));
}

pub fn check_audit_validation_answers(epoch: &str)
    requires cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(epoch@), Some(0)),
{
    let mut audit = ResourceAuthorizationAudit {
        target: ResourceTarget::Sandbox { sandbox_id: SandboxId("sandbox".to_owned()) },
        sandbox_id: SandboxId("sandbox".to_owned()),
        sandbox_created_at: epoch.to_owned(),
        owner: ResourceOwner::Person { subject: SubjectId("owner".to_owned()) },
        actor: ResourceActor::Human { subject: SubjectId("owner".to_owned()) },
        policy_revision: 0,
        capability: ResourceCapability::ViewHistory,
        captured_at: epoch.to_owned(),
        observations: Vec::new(),
    };
    let mut unrelated = ResourceAuthorityObservation {
        capabilities: Vec::new(),
        basis: ResourceAuthorizationBasis::GlobalOperator,
    };
    unrelated.capabilities.push(ResourceCapability::ManageSharing);
    audit.observations.push(unrelated);
    proof {
        assert forall |i: int| 0 <= i < audit.observations@.len() implies
            !(#[trigger] audit.observations@[i]).capabilities@.contains(audit.capability) by {
            assert(i == 0);
            assert(audit.observations@[i].capabilities@ =~= seq![ResourceCapability::ManageSharing]);
        }
        assert(!audit_has_evidence(&audit, 60));
    }
    let ungranted = audit.validate_retained(60);
    let mut granting = ResourceAuthorityObservation {
        capabilities: Vec::new(),
        basis: ResourceAuthorizationBasis::PersonalOwner,
    };
    granting.capabilities.push(ResourceCapability::ViewHistory);
    audit.observations.push(granting);
    proof {
        reveal_strlit("sandbox");
        assert(audit_has_header(&audit));
        assert forall |i: int| 0 <= i < audit.observations@.len() implies
            #[trigger] audit_evidence_at(&audit, i, 60) by {
            let facts = Observation {
                has_capabilities: true,
                grants_requested_capability: i == 1,
                basis: Basis::Independent,
            };
            let capabilities = audit.observations@[i].capabilities@;
            if i == 0 {
                assert(capabilities =~= seq![ResourceCapability::ManageSharing]);
                assert(audit.observations@[i].basis is GlobalOperator);
            } else {
                assert(i == 1);
                assert(capabilities =~= seq![ResourceCapability::ViewHistory]);
                assert(0 <= 0 < capabilities.len() && capabilities[0] == audit.capability);
                assert(capabilities.contains(audit.capability));
                assert(audit.observations@[i].basis is PersonalOwner);
            }
            assert(audit_observation_facts(&audit.observations@[i], audit.capability, facts));
            assert(audit_observation(&facts, audit.policy_revision, 60, true));
        }
        let capabilities = audit.observations@[1].capabilities@;
        assert(capabilities =~= seq![ResourceCapability::ViewHistory]);
        assert(0 <= 0 < capabilities.len() && capabilities[0] == audit.capability);
        assert(capabilities.contains(audit.capability));
        assert(exists |i: int| 0 <= i < audit.observations@.len()
            && (#[trigger] audit.observations@[i]).capabilities@.contains(audit.capability));
        assert(audit_has_evidence(&audit, 60));
    }
    let granted = audit.validate_retained(60);
    assert(granted is Ok && ungranted is Err); // checks audit_validation with check_audit_validation_answers in authorization_audit_fields_and_refusals
}

pub fn check_audit_share_facts(grant: &ResourceGrantObservation) {
    let observed = share_facts(grant);
    assert(observed.id_present == (exists|i: int| 0 <= i < grant.id@.len() && !(#[trigger] grant.id@[i]).is_whitespace())); // checks audit_share_facts with check_audit_share_facts in authorization_audit_projects_actual_capability_and_identity
    assert(observed.revision == grant.revision);
}

pub fn check_audit_observation_facts(
    authority: &ResourceAuthorityObservation,
    requested: ResourceCapability,
) {
    let observed = observation_facts(authority, requested);
    assert(observed.grants_requested_capability == (exists|i: int| 0 <= i < authority.capabilities@.len() && #[trigger] authority.capabilities@[i] == requested)); // checks audit_observation_facts with check_audit_observation_facts in authorization_audit_projects_actual_capability_and_identity
    assert(!observed.has_capabilities == (authority.capabilities@.len() == 0));
    proof {
        use ResourceAuthorizationBasis as Stored;
        match (&authority.basis, &observed.basis) {
            (Stored::PersonalOwner | Stored::GlobalOperator, Basis::Independent) => {}
            (
                Stored::ExternalBinding { binding_id, generation },
                Basis::Binding { id_present, generation: projected },
            ) => {
                assert(*projected == *generation);
                assert(*id_present == (exists|i: int|
                    0 <= i < binding_id@.len() && !(#[trigger] binding_id@[i]).is_whitespace()));
            }
            (
                Stored::ShareRecipient { subject, share },
                Basis::Recipient { subject_present, share: projected },
            ) => {
                assert(*subject_present == (exists|i: int|
                    0 <= i < subject.0@.len() && !(#[trigger] subject.0@[i]).is_whitespace()));
                assert(projected.revision == share.revision);
            }
            (
                Stored::Organization { issuer, organization, observed_at, expires_at, share, .. },
                Basis::Organization {
                    issuer_present, organization_present, start, end, share: projected,
                },
            ) => {
                assert(*issuer_present == (exists|i: int|
                    0 <= i < issuer@.len() && !(#[trigger] issuer@[i]).is_whitespace()));
                assert(*organization_present == (exists|i: int|
                    0 <= i < organization.0@.len() && !(#[trigger] organization.0@[i]).is_whitespace()));
                assert((*projected is Some) == (*share is Some));
                assert(cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(observed_at@), *start));
                assert(cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(expires_at@), *end));
            }
            _ => { assert(false); }
        }
    }
}

pub fn check_audit_concrete_projections() {
    let grant = ResourceGrantObservation {
        id: " ".to_owned(),
        revision: 11,
        mode: ShareMode::View,
        selector: ResourceSelector::Sandbox { sandbox_id: SandboxId("sandbox".to_owned()) },
    };
    let projected = share_facts(&grant);
    proof {
        reveal_strlit(" ");
        assert(" "@ =~= seq![' ']);
    }
    assert(!projected.id_present && projected.revision == 11);

    let mut grants = ResourceAuthorityObservation {
        capabilities: Vec::new(),
        basis: ResourceAuthorizationBasis::PersonalOwner,
    };
    grants.capabilities.push(ResourceCapability::ManageSharing);
    let wrong = observation_facts(&grants, ResourceCapability::ViewHistory);
    assert(!wrong.grants_requested_capability);
    grants.capabilities.push(ResourceCapability::ViewHistory);
    let exact = observation_facts(&grants, ResourceCapability::ViewHistory);
    assert(grants.capabilities@[1] == ResourceCapability::ViewHistory);
    assert(grants.capabilities@.contains(ResourceCapability::ViewHistory));
    assert(exact.grants_requested_capability && exact.basis is Independent);
}

}
