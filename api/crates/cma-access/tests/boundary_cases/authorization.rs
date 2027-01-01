use std::time::{Duration, SystemTime};

use cma_access::{AccessDecision, CallerContext, OrganizationMembership};
use cma_types::resource_access::*;
use cma_types::{AgentId, Authorization, Caller, Capability, LaunchId, SandboxId, SubjectId};
use ResourceCapability::*;

fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000)
}
fn person(subject: &str) -> ResourceOwner {
    ResourceOwner::Person {
        subject: SubjectId::new(subject),
    }
}
fn context(subject: &str) -> CallerContext {
    CallerContext {
        credential_source: CredentialSource::Retained,
        caller: Caller::new(
            SubjectId::new(subject),
            Authorization::new([Capability::UseOwnSandboxes]),
        ),
        credential: CredentialContext {
            issuer: "https://identity.test".into(),
            subject: SubjectId::new(subject),
            credential_id: "credential-a".into(),
        },
        actor: ResourceActor::Human {
            subject: SubjectId::new(subject),
        },
        memberships: Vec::new(),
    }
}
fn member(subject: &str, org: &str, role: OrganizationRole) -> CallerContext {
    let mut result = context(subject);
    result.memberships.push(
        OrganizationMembership::new(
            result.credential.clone(),
            SubjectId::new(org),
            role,
            now(),
            now() + Duration::from_secs(3600),
        )
        .unwrap(),
    );
    result
}
fn scope(owner: ResourceOwner) -> ResourceScope {
    ResourceScope {
        sandbox_id: SandboxId("sandbox".into()),
        agent_id: Some(AgentId("agent".into())),
        owner,
        sharing_isolation: SharingIsolation::Unproved,
    }
}
fn decision(
    caller: &CallerContext,
    scope: &ResourceScope,
    shares: &[ResourceShare],
) -> AccessDecision {
    AccessDecision::evaluate(caller, scope, shares, AccessPurpose::Read, now()).unwrap()
}
fn share(mode: ShareMode) -> ResourceShare {
    ResourceShare {
        id: "share-a".into(),
        owner: person("owner"),
        selector: ResourceSelector::Agent {
            agent_id: AgentId("agent".into()),
        },
        target_org_id: SubjectId::new("org"),
        link: None,
        mode,
        issuer_actor: ResourceActor::Human {
            subject: SubjectId::new("owner"),
        },
        created_at: cma_types::rfc3339_at(now()),
        revoked_at: None,
        revision: 1,
    }
}

#[test]
fn legacy_identity_is_personal_even_when_its_subject_looks_like_an_org() {
    let resource = scope(person("org"));
    let own = decision(&context("org"), &resource, &[]);
    assert!(own.allows(ManageSharing));
    assert_eq!(own.revalidate_at, None);
    let unrelated = decision(
        &member("admin", "org", OrganizationRole::Admin),
        &resource,
        &[],
    );
    assert_eq!(unrelated.require(ViewHistory), Err(AccessError::NotFound));
    assert_eq!(
        AccessDecision::personal(&context("other").caller, &SubjectId::new("org"))
            .require(Interact),
        Err(AccessError::NotFound)
    );
    let mut no_capability = context("org");
    no_capability.caller.authorization = Authorization::none();
    assert_eq!(
        decision(&no_capability, &resource, &[]).require(ViewHistory),
        Err(AccessError::NotFound)
    );
}

#[test]
fn org_role_matrix_retains_the_actual_actor_and_excludes_platform_authority() {
    let resource = scope(ResourceOwner::Organization {
        subject: SubjectId::new("org"),
    });
    for role in [
        OrganizationRole::Admin,
        OrganizationRole::Member,
        OrganizationRole::Viewer,
    ] {
        let caller = member("human", "org", role);
        let access = decision(&caller, &resource, &[]);
        assert!(access.allows(ViewHistory));
        assert!(access.allows(ViewFiles));
        for capability in [
            Interact,
            ResolveApproval,
            OperateAgent,
            ManageSandbox,
            ManageBridge,
            ManageSharing,
        ] {
            assert_eq!(access.allows(capability), role == OrganizationRole::Admin);
        }
        assert_eq!(
            caller.actor,
            ResourceActor::Human {
                subject: SubjectId::new("human")
            }
        );
        assert_eq!(caller.caller.subject.as_str(), "human");
        assert!(!caller
            .caller
            .authorization
            .allows(Capability::ControlAnySandbox));
        assert_eq!(access.revalidate_at, Some(now() + MAX_MEMBERSHIP_AGE));
    }
    assert_eq!(
        decision(&context("former"), &resource, &[]).require(ViewHistory),
        Err(AccessError::NotFound)
    );
}

#[test]
fn membership_has_a_fixed_expiry_and_mutations_need_new_evidence() {
    let resource = scope(ResourceOwner::Organization {
        subject: SubjectId::new("org"),
    });
    let caller = member("human", "org", OrganizationRole::Admin);
    let check = |at, purpose| AccessDecision::evaluate(&caller, &resource, &[], purpose, at);
    assert!(check(now() + Duration::from_secs(59), AccessPurpose::Read).is_ok());
    assert_eq!(
        check(now() + MAX_MEMBERSHIP_AGE, AccessPurpose::Read),
        Err(AccessError::RevalidationRequired)
    );
    let later = now() + Duration::from_secs(1);
    assert_eq!(
        check(later, AccessPurpose::Mutation { started_at: later }),
        Err(AccessError::RevalidationRequired)
    );
    assert_eq!(
        check(now(), AccessPurpose::Mutation { started_at: later }),
        Err(AccessError::RevalidationRequired)
    );
    assert!(check(now(), AccessPurpose::Mutation { started_at: now() })
        .unwrap()
        .allows(Interact));
    for excess in [Duration::from_nanos(1), Duration::from_secs(1)] {
        let mut forged = caller.clone();
        forged.memberships[0].expires_at += excess;
        assert_eq!(
            AccessDecision::evaluate(&forged, &resource, &[], AccessPurpose::Read, now()),
            Err(AccessError::RevalidationRequired)
        );
    }
    let mut forged = caller.clone();
    forged.memberships[0].observed_at += Duration::from_secs(1);
    assert_eq!(
        AccessDecision::evaluate(&forged, &resource, &[], AccessPurpose::Read, now()),
        Err(AccessError::RevalidationRequired)
    );
}

#[tokio::test(start_paused = true)]
async fn membership_constructor_caps_lifetime_and_refuses_empty_windows() {
    let credential = context("reader").credential;
    let create = |organization, seconds| {
        OrganizationMembership::new(
            credential.clone(),
            SubjectId::new(organization),
            OrganizationRole::Viewer,
            now(),
            now() + Duration::from_secs(seconds),
        )
    };
    let clock = tokio::time::Instant::now();
    for (credential_age, expires_in) in [(30, 30), (60, 60), (90, 60)] {
        let membership = create("org", credential_age).unwrap();
        assert_eq!(
            membership.expires_at,
            now() + Duration::from_secs(expires_in)
        );
        assert_eq!(
            membership.monotonic_deadline(),
            clock + Duration::from_secs(expires_in)
        );
    }
    assert_eq!(create("org", 0), Err(MembershipError::InvalidEvidence));
    assert_eq!(create(" ", 30), Err(MembershipError::InvalidEvidence));
    let before_epoch = SystemTime::UNIX_EPOCH - Duration::from_secs(90);
    let earlier_credential = SystemTime::UNIX_EPOCH - Duration::from_secs(45);
    let before_epoch_membership = OrganizationMembership::new(
        credential,
        SubjectId::new("org"),
        OrganizationRole::Viewer,
        before_epoch,
        earlier_credential,
    )
    .unwrap();
    assert_eq!(before_epoch_membership.expires_at, earlier_credential);
    assert_eq!(
        before_epoch_membership.monotonic_deadline(),
        clock + Duration::from_secs(45)
    );
}

#[tokio::test(start_paused = true)]
async fn tightening_membership_deadline_never_extends_it() {
    let mut caller = member("reader", "org", OrganizationRole::Viewer);
    let clock = tokio::time::Instant::now();
    let expiry = clock + Duration::from_secs(30);
    let evidence = &mut caller.memberships[0];
    evidence.bound_monotonic_deadline(expiry);
    evidence.bound_monotonic_deadline(clock + Duration::from_secs(45));
    assert_eq!(evidence.monotonic_deadline(), expiry);
    assert_eq!(evidence.expires_at, now() + Duration::from_secs(60));
    tokio::time::advance(Duration::from_secs(30)).await;
    assert!(!evidence.is_current(&caller.credential, now()));
}

#[tokio::test(start_paused = true)]
async fn combined_share_grants_use_the_earliest_deadline_on_both_clocks() {
    let mut caller = context("reader");
    let mut quick = share(ShareMode::View);
    quick.id = "quick".into();
    quick.target_org_id = SubjectId::new("quick-org");
    let mut slow = share(ShareMode::View);
    slow.id = "slow".into();
    slow.target_org_id = SubjectId::new("slow-org");
    for (grant, seconds) in [(&quick, 10), (&slow, 30)] {
        caller.memberships.push(
            OrganizationMembership::new(
                caller.credential.clone(),
                grant.target_org_id.clone(),
                OrganizationRole::Viewer,
                now(),
                now() + Duration::from_secs(seconds),
            )
            .unwrap(),
        );
    }
    let resource = scope(person("owner"));
    let first_expiry = Duration::from_secs(10);
    let clock = tokio::time::Instant::now();
    for shares in [[quick.clone(), slow.clone()], [slow, quick]] {
        let access = decision(&caller, &resource, &shares);
        assert_eq!(access.revalidate_at, Some(now() + first_expiry));
        assert_eq!(
            access.revalidation_deadline(ViewHistory),
            Some(clock + first_expiry)
        );
    }
}

#[test]
fn identity_issuer_credential_and_org_evidence_cannot_cross_boundaries() {
    let resource = scope(ResourceOwner::Organization {
        subject: SubjectId::new("org"),
    });
    for mutation in 0..6 {
        let mut caller = member("human", "org", OrganizationRole::Admin);
        match mutation {
            0 => caller.memberships[0].credential.subject = SubjectId::new("other"),
            1 => caller.memberships[0].credential.issuer = "https://other.test".into(),
            2 => caller.memberships[0].credential.credential_id = "replacement".into(),
            3 => caller.memberships[0].organization = SubjectId::new("other-org"),
            4 => {
                caller.actor = ResourceActor::Human {
                    subject: SubjectId::new("org"),
                }
            }
            _ => caller.caller.subject = SubjectId::new("org"),
        }
        assert_eq!(
            decision(&caller, &resource, &[]).require(Interact),
            Err(AccessError::NotFound)
        );
    }
    let mut duplicate = member("human", "org", OrganizationRole::Admin);
    let mut foreign = duplicate.memberships[0].clone();
    foreign.credential.credential_id = "another-credential".into();
    duplicate.memberships.insert(0, foreign.clone());
    duplicate.memberships.push(foreign);
    assert!(decision(&duplicate, &resource, &[]).allows(Interact));
    duplicate.memberships.push(duplicate.memberships[1].clone());
    assert_eq!(
        AccessDecision::evaluate(&duplicate, &resource, &[], AccessPurpose::Read, now()),
        Err(AccessError::RevalidationRequired)
    );
}

#[test]
fn channel_and_delegation_attribution_cannot_become_an_ambient_owner() {
    let resource = scope(person("owner"));
    for actor in [
        ResourceActor::Channel {
            bridge_id: "bridge".into(),
            grant_id: "grant".into(),
            platform: "telegram".into(),
            chat_id: "chat".into(),
            sender_id: "sender".into(),
        },
        ResourceActor::Api {
            subject: SubjectId::new("owner"),
            delegation_id: Some("delegation".into()),
        },
    ] {
        let mut caller = context("owner");
        caller.actor = actor;
        caller.caller.authorization =
            Authorization::new([Capability::UseOwnSandboxes, Capability::ControlAnySandbox]);
        assert_eq!(
            decision(&caller, &resource, &[]).require(ViewHistory),
            Err(AccessError::NotFound)
        );
    }
    let mut trigger = context("owner");
    trigger.actor = ResourceActor::Trigger {
        subject: trigger.caller.subject.clone(),
        launch_id: LaunchId("launch".into()),
    };
    assert!(trigger.validate_principal());
    trigger.actor = ResourceActor::Trigger {
        subject: SubjectId::new("other"),
        launch_id: LaunchId("launch".into()),
    };
    assert!(!trigger.validate_principal());
    let mut delegated = context("owner");
    delegated.actor = ResourceActor::Api {
        subject: delegated.caller.subject.clone(),
        delegation_id: Some("delegation".into()),
    };
    delegated.credential_source = CredentialSource::delegated("other-delegation");
    assert_eq!(
        decision(&delegated, &resource, &[]).require(ViewHistory),
        Err(AccessError::NotFound)
    );
    delegated.credential_source = CredentialSource::delegated("delegation");
    assert_eq!(
        decision(&delegated, &resource, &[]).require(ViewHistory),
        Ok(())
    );
    delegated.actor = ResourceActor::Human {
        subject: delegated.caller.subject.clone(),
    };
    assert_eq!(
        decision(&delegated, &resource, &[]).require(ViewHistory),
        Err(AccessError::NotFound)
    );
}

#[test]
fn narrow_view_share_does_not_grant_files_siblings_sandbox_or_resharing() {
    let grant = share(ShareMode::View);
    let resource = scope(person("owner"));
    for role in [
        OrganizationRole::Admin,
        OrganizationRole::Member,
        OrganizationRole::Viewer,
    ] {
        let caller = member("recipient", "org", role);
        let access = decision(&caller, &resource, std::slice::from_ref(&grant));
        assert!(access.allows(ViewHistory));
        for capability in [
            ViewFiles,
            Interact,
            ResolveApproval,
            OperateAgent,
            ManageSandbox,
            ManageSharing,
            ManageBridge,
        ] {
            assert_eq!(access.require(capability), Err(AccessError::Forbidden));
        }
        for agent_id in [None, Some(AgentId("sibling".into()))] {
            let other = ResourceScope {
                agent_id,
                ..resource.clone()
            };
            assert_eq!(
                decision(&caller, &other, std::slice::from_ref(&grant)).require(ViewHistory),
                Err(AccessError::NotFound)
            );
        }
    }
}

#[test]
fn interactive_narrow_share_requires_current_isolation_or_whole_sandbox_grant() {
    let narrow = share(ShareMode::OrgRoles);
    let mut resource = scope(person("owner"));
    let admin = member("recipient", "org", OrganizationRole::Admin);
    assert_eq!(
        narrow.require_safe_interaction(&resource, &[]),
        Err(AccessError::UnsafeInteractiveShare)
    );
    assert!(!decision(&admin, &resource, std::slice::from_ref(&narrow)).allows(Interact));
    resource.sharing_isolation = SharingIsolation::IndependentlyIsolated;
    narrow.require_safe_interaction(&resource, &[]).unwrap();
    let access = decision(&admin, &resource, std::slice::from_ref(&narrow));
    assert!(access.allows(Interact));
    assert!(!access.allows(ManageSandbox));
    resource.sharing_isolation = SharingIsolation::Unproved;
    let mut whole = narrow.clone();
    whole.id = "whole".into();
    whole.selector = ResourceSelector::Sandbox {
        sandbox_id: resource.sandbox_id.clone(),
    };
    narrow
        .require_safe_interaction(&resource, std::slice::from_ref(&whole))
        .unwrap();
    let access = decision(&admin, &resource, &[narrow.clone(), whole.clone()]);
    assert!(access.allows(Interact));
    assert!(access.allows(ManageSandbox));
    assert!(!access.allows(ManageSharing));
    let mut unrelated = whole.clone();
    unrelated.target_org_id = SubjectId::new("other-org");
    assert!(!decision(&admin, &resource, &[narrow.clone(), unrelated]).allows(Interact));
    let mut view_only = whole.clone();
    view_only.mode = ShareMode::View;
    assert!(!decision(&admin, &resource, &[narrow.clone(), view_only]).allows(Interact));
    whole.revoked_at = Some(cma_types::rfc3339_at(now()));
    assert_eq!(
        narrow.require_safe_interaction(&resource, std::slice::from_ref(&whole)),
        Err(AccessError::UnsafeInteractiveShare)
    );
    assert!(!decision(&admin, &resource, &[narrow, whole]).allows(Interact));
}

#[test]
fn revocation_and_expired_optional_grants_preserve_independent_access() {
    let resource = scope(person("owner"));
    let mut first = share(ShareMode::View);
    first.revoked_at = Some(cma_types::rfc3339_at(now()));
    let admin = member("recipient", "org", OrganizationRole::Admin);
    assert_eq!(
        decision(&admin, &resource, std::slice::from_ref(&first)).require(ViewHistory),
        Err(AccessError::NotFound)
    );
    let mut second = share(ShareMode::View);
    second.id = "independent".into();
    second.target_org_id = SubjectId::new("second-org");
    let mut recipient = member("recipient", "second-org", OrganizationRole::Viewer);
    let mut stale = OrganizationMembership::new(
        recipient.credential.clone(),
        SubjectId::new("org"),
        OrganizationRole::Admin,
        now() - Duration::from_secs(61),
        now() + Duration::from_secs(60),
    )
    .unwrap();
    stale.expires_at = now() - Duration::from_secs(1);
    recipient.memberships.push(stale.clone());
    first.revoked_at = None;
    assert!(decision(&recipient, &resource, &[first.clone(), second]).allows(ViewHistory));
    let mut owner = context("owner");
    stale.credential = owner.credential.clone();
    owner.memberships.push(stale);
    let own = decision(&owner, &resource, &[first]);
    assert!(own.allows(Interact));
    assert_eq!(own.revalidate_at, None);
}

#[test]
fn operator_access_is_explicit_and_does_not_grant_share_or_bridge_custody() {
    let resource = scope(person("owner"));
    let mut reader = context("operator");
    reader.caller.authorization = Authorization::new([Capability::ReadAllSandboxes]);
    let access = decision(&reader, &resource, &[]);
    assert!(access.allows(ViewHistory));
    assert!(!access.allows(Interact));
    reader.caller.authorization = Authorization::new([Capability::ControlAnySandbox]);
    let access = decision(&reader, &resource, &[]);
    assert!(access.allows(ManageSandbox));
    assert!(!access.allows(ManageSharing));
    assert!(!access.allows(ManageBridge));
}

#[tokio::test(start_paused = true)]
async fn wall_clock_rollback_cannot_extend_a_membership_observation() {
    let caller = member("human", "org", OrganizationRole::Admin);
    let evidence = &caller.memberships[0];
    assert!(evidence.is_current(&caller.credential, now()));
    tokio::time::advance(MAX_MEMBERSHIP_AGE).await;
    assert!(!evidence.is_current(&caller.credential, now()));
}

#[tokio::test(start_paused = true)]
async fn held_decisions_expire_without_removing_independent_operator_reads() {
    let resource = scope(ResourceOwner::Organization {
        subject: SubjectId::new("org"),
    });
    let mut caller = member("human", "org", OrganizationRole::Admin);
    caller.caller.authorization =
        Authorization::new([Capability::UseOwnSandboxes, Capability::ReadAllSandboxes]);
    let access = decision(&caller, &resource, &[]);
    assert!(access.allows(Interact));
    assert!(access.allows(ManageBridge));
    assert_eq!(access.revalidation_deadline(ViewHistory), None);
    assert_eq!(
        access.revalidation_deadline(Interact),
        Some(caller.memberships[0].monotonic_deadline())
    );
    tokio::time::advance(MAX_MEMBERSHIP_AGE).await;
    assert_eq!(
        access.require(Interact),
        Err(AccessError::RevalidationRequired)
    );
    assert_eq!(access.require(ViewHistory), Ok(()));
    assert!(!access.capabilities().any(|cap| cap == Interact));
    let refreshed =
        AccessDecision::evaluate(&caller, &resource, &[], AccessPurpose::Read, now()).unwrap();
    assert!(refreshed.allows(ViewHistory));
    assert!(!refreshed.allows(Interact));
}

#[test]
fn ordered_share_grants_publish_exact_revisions_including_duplicates() {
    let recipient = member("recipient", "org", OrganizationRole::Viewer);
    let resource = scope(person("owner"));
    let mut link = share(ShareMode::ViewWrite);
    link.id = "direct".into();
    link.revision = 7;
    link.target_org_id = SubjectId::new("");
    link.link = Some(AgentShareLink {
        audience: AgentShareAudience::Public,
        token_sha256: "a".repeat(64),
        accepted_subjects: vec![recipient.caller.subject.clone()],
    });
    let mut organization = share(ShareMode::View);
    organization.id = "organization".into();
    organization.revision = 11;
    let mut revoked = organization.clone();
    revoked.id = "revoked".into();
    revoked.revision = 13;
    revoked.revoked_at = Some(revoked.created_at.clone());

    let access = decision(
        &recipient,
        &resource,
        &[link.clone(), revoked, organization, link],
    );
    assert_eq!(
        access.share_revisions,
        vec![
            ("direct".into(), 7),
            ("organization".into(), 11),
            ("direct".into(), 7)
        ]
    );
    assert_eq!(
        access.capabilities().collect::<Vec<_>>(),
        [
            ViewDetails,
            ViewHistory,
            ViewArtifacts,
            ViewFiles,
            Interact,
            ResolveApproval,
            OperateAgent
        ]
    );
    assert_eq!(access.audit_observations().len(), 3);
    assert!(matches!(
        &access.audit_observations()[1].basis,
        ResourceAuthorizationBasis::Organization { share: Some(grant), .. }
            if grant.id == "organization" && grant.revision == 11
    ));
}

#[test]
fn audit_observations_separate_operator_and_membership_capabilities() {
    let mut caller = member("reader", "org", OrganizationRole::Viewer);
    caller.caller.authorization =
        Authorization::new([Capability::UseOwnSandboxes, Capability::ControlAnySandbox]);
    let mut share = share(ShareMode::OrgRoles);
    share.selector = ResourceSelector::Sandbox {
        sandbox_id: SandboxId("sandbox".into()),
    };
    let resource = scope(person("owner"));
    let access = decision(&caller, &resource, &[share.clone()]);
    let observations = access.audit_observations();
    assert_eq!(observations.len(), 2);
    assert!(matches!(
        observations[0].basis,
        ResourceAuthorizationBasis::GlobalOperator
    ));
    assert_eq!(
        observations[0].capabilities,
        [
            ViewDetails,
            ViewHistory,
            ViewArtifacts,
            ViewFiles,
            Interact,
            ResolveApproval,
            OperateAgent,
            ManageSandbox,
        ]
    );
    assert_eq!(
        observations[1].capabilities,
        [ViewDetails, ViewHistory, ViewArtifacts, ViewFiles]
    );
    assert!(
        matches!(&observations[1].basis, ResourceAuthorizationBasis::Organization {
        organization, role: OrganizationRole::Viewer, share: Some(observed), ..
    } if organization.as_str() == "org" && observed.id == share.id && observed.revision == share.revision)
    );
    caller.caller.authorization = Authorization::new([Capability::UseOwnSandboxes]);
    let membership_only = decision(&caller, &resource, &[share]);
    assert_eq!(membership_only.audit_observations(), &observations[1..]);
}

#[test]
fn personal_admission_requires_the_exact_owner_and_own_use_grant() {
    let owner = SubjectId::new("owner");
    let own = context("owner").caller;
    let stranger = context("stranger").caller;
    let operator = Caller::new(
        owner.clone(),
        Authorization::new([Capability::ControlAnySandbox]),
    );

    for caller in [stranger, operator] {
        let denied = AccessDecision::personal(&caller, &owner);
        assert_eq!(denied.require(ManageSharing), Err(AccessError::NotFound));
        assert!(denied.audit_observations().is_empty());
    }
    let admitted = AccessDecision::personal(&own, &owner);
    assert_eq!(admitted.require(ManageSharing), Ok(()));
    assert_eq!(
        admitted.audit_observations()[0].basis,
        ResourceAuthorizationBasis::PersonalOwner,
    );
}

#[test]
fn audit_org_owner_and_unsafe_narrow_share_never_invent_capabilities() {
    let caller = member("admin", "org", OrganizationRole::Admin);
    let owner = decision(
        &caller,
        &scope(ResourceOwner::Organization {
            subject: SubjectId::new("org"),
        }),
        &[],
    );
    assert!(owner.audit_observations()[0]
        .capabilities
        .contains(&ManageSharing));
    assert!(matches!(
        owner.audit_observations()[0].basis,
        ResourceAuthorizationBasis::Organization { share: None, .. }
    ));
    let narrow = decision(
        &caller,
        &scope(person("owner")),
        &[share(ShareMode::OrgRoles)],
    );
    assert_eq!(
        narrow.audit_observations()[0].capabilities,
        vec![ViewDetails, ViewHistory, ViewArtifacts]
    );
    assert!(!narrow.allows(Interact));
    let own = decision(
        &context("owner"),
        &scope(person("owner")),
        &[share(ShareMode::OrgRoles)],
    );
    assert_eq!(own.audit_observations().len(), 1);
    assert!(matches!(
        own.audit_observations()[0].basis,
        ResourceAuthorizationBasis::PersonalOwner
    ));
}

#[test]
fn capability_profiles_preserve_exact_grant_sets() {
    fn assert_grants(decision: AccessDecision, expected: &[ResourceCapability]) {
        assert_eq!(decision.capabilities().collect::<Vec<_>>(), expected);
    }

    let owner = context("owner");
    let resource = scope(person("owner"));
    assert_grants(
        AccessDecision::personal(&owner.caller, &owner.caller.subject),
        &[
            ViewDetails,
            ViewHistory,
            ViewArtifacts,
            ViewFiles,
            Interact,
            ResolveApproval,
            OperateAgent,
            ManageSandbox,
            ManageBridge,
            ManageSharing,
        ],
    );

    let mut operator = context("operator");
    operator.caller.authorization = Authorization::new([Capability::ReadAllSandboxes]);
    assert_grants(
        decision(&operator, &resource, &[]),
        &[ViewDetails, ViewHistory, ViewArtifacts, ViewFiles],
    );
    operator.caller.authorization = Authorization::new([Capability::ControlAnySandbox]);
    assert_grants(
        decision(&operator, &resource, &[]),
        &[
            ViewDetails,
            ViewHistory,
            ViewArtifacts,
            ViewFiles,
            Interact,
            ResolveApproval,
            OperateAgent,
            ManageSandbox,
        ],
    );

    let reader = member("reader", "org", OrganizationRole::Viewer);
    assert_grants(
        decision(&reader, &resource, &[share(ShareMode::View)]),
        &[ViewDetails, ViewHistory, ViewArtifacts],
    );
    let org_scope = scope(ResourceOwner::Organization {
        subject: SubjectId::new("org"),
    });
    assert_grants(
        decision(&reader, &org_scope, &[]),
        &[ViewDetails, ViewHistory, ViewArtifacts, ViewFiles],
    );

    let mut isolated = resource.clone();
    isolated.sharing_isolation = SharingIsolation::IndependentlyIsolated;
    let org_admin = member("admin", "org", OrganizationRole::Admin);
    assert_grants(
        decision(&org_admin, &isolated, &[share(ShareMode::OrgRoles)]),
        &[
            ViewDetails,
            ViewHistory,
            ViewArtifacts,
            Interact,
            ResolveApproval,
            OperateAgent,
        ],
    );
    let mut link = share(ShareMode::ViewWrite);
    link.target_org_id = SubjectId::new("");
    link.link = Some(AgentShareLink {
        audience: AgentShareAudience::Public,
        token_sha256: "a".repeat(64),
        accepted_subjects: vec![reader.caller.subject.clone()],
    });
    assert_grants(
        decision(&reader, &resource, &[link]),
        &[
            ViewDetails,
            ViewHistory,
            ViewArtifacts,
            ViewFiles,
            Interact,
            ResolveApproval,
            OperateAgent,
        ],
    );
    let agent_binding = AccessDecision::binding("bound-agent", 7, false);
    assert_eq!(
        agent_binding.audit_observations(),
        &[ResourceAuthorityObservation {
            capabilities: vec![ViewDetails, ViewHistory, Interact, OperateAgent],
            basis: ResourceAuthorizationBasis::ExternalBinding {
                binding_id: "bound-agent".into(),
                generation: 7,
            },
        }],
    );
    assert_grants(
        agent_binding,
        &[ViewDetails, ViewHistory, Interact, OperateAgent],
    );
    assert_grants(
        AccessDecision::binding("binding", 1, true),
        &[ManageSandbox],
    );
    let launch = AccessDecision::guild_launch(OperateAgent);
    assert!(launch.is_guild_launch());
    assert_eq!(
        launch.audit_observations()[0].basis,
        ResourceAuthorizationBasis::PersonalOwner,
    );
    assert_eq!(launch.audit_observations()[0].capabilities, [OperateAgent]);
    assert_grants(launch, &[OperateAgent]);
}

#[test]
fn organization_link_needs_explicit_consent_and_current_audience_membership() {
    let resource = scope(person("owner"));
    let recipient = member("recipient", "org", OrganizationRole::Viewer);
    let mut grant = share(ShareMode::ViewWrite);
    grant.target_org_id = SubjectId::new("");
    grant.link = Some(AgentShareLink {
        audience: AgentShareAudience::Organization {
            organization_id: SubjectId::new("org"),
        },
        token_sha256: "a".repeat(64),
        accepted_subjects: vec![SubjectId::new("someone-else")],
    });
    assert_eq!(
        decision(&recipient, &resource, std::slice::from_ref(&grant)).require(Interact),
        Err(AccessError::NotFound),
    );
    grant.link.as_mut().unwrap().accepted_subjects = vec![SubjectId::new("recipient")];
    for wrong_membership in [
        context("recipient"),
        member("recipient", "other-org", OrganizationRole::Admin),
    ] {
        assert_eq!(
            decision(&wrong_membership, &resource, std::slice::from_ref(&grant)).require(Interact),
            Err(AccessError::NotFound),
        );
    }
    let started_at = now() + Duration::from_nanos(1);
    assert_eq!(
        AccessDecision::evaluate(
            &recipient,
            &resource,
            std::slice::from_ref(&grant),
            AccessPurpose::Mutation { started_at },
            started_at,
        ),
        Err(AccessError::RevalidationRequired),
    );
    let access = decision(&recipient, &resource, &[grant]);
    assert!(matches!(
        access.audit_observations(),
        [ResourceAuthorityObservation {
            basis: ResourceAuthorizationBasis::Organization {
                organization,
                role: OrganizationRole::Viewer,
                share: Some(observed),
                ..
            },
            ..
        }] if organization.as_str() == "org" && observed.id == "share-a" && observed.revision == 1
    ));
    assert_eq!(
        access.capabilities().collect::<Vec<_>>(),
        [
            ViewDetails,
            ViewHistory,
            ViewArtifacts,
            ViewFiles,
            Interact,
            ResolveApproval,
            OperateAgent,
        ],
    );
}

#[tokio::test(start_paused = true)]
async fn home_mutation_requires_owner_or_current_accepted_view_write_link() {
    use cma_access::require_home_mutation;
    let owner = context("owner");
    let recipient = context("recipient");
    let resource = scope(person("owner"));
    let actor = &recipient.caller.subject;
    let mut link = share(ShareMode::ViewWrite);
    link.target_org_id = SubjectId::new("");
    link.link = Some(AgentShareLink {
        audience: AgentShareAudience::Public,
        token_sha256: "a".repeat(64),
        accepted_subjects: vec![actor.clone()],
    });
    let clock = tokio::time::Instant::now();
    let granted = decision(&recipient, &resource, std::slice::from_ref(&link));
    assert_eq!(granted.revalidate_at, Some(now() + Duration::from_secs(30)));
    assert_eq!(
        granted.revalidation_deadline(ViewHistory),
        Some(clock + Duration::from_secs(30))
    );
    assert_eq!(
        require_home_mutation(&granted, std::slice::from_ref(&link), actor),
        Ok(())
    );
    assert_eq!(
        require_home_mutation(&granted, &[], actor),
        Err(AccessError::Forbidden)
    );
    assert_eq!(
        require_home_mutation(&granted, std::slice::from_ref(&link), &owner.caller.subject),
        Err(AccessError::Forbidden)
    );
    let mut changed = link.clone();
    changed.revision += 1;
    assert_eq!(
        require_home_mutation(&granted, &[changed], actor),
        Err(AccessError::Forbidden)
    );
    let mut renamed = link.clone();
    renamed.id = "another-link".into();
    assert_eq!(
        require_home_mutation(&granted, &[renamed], actor),
        Err(AccessError::Forbidden)
    );
    let mut view_only = link.clone();
    view_only.mode = ShareMode::View;
    assert_eq!(
        require_home_mutation(&granted, std::slice::from_ref(&view_only), actor),
        Err(AccessError::Forbidden)
    );
    assert_eq!(
        require_home_mutation(&granted, &[view_only, link.clone()], actor),
        Ok(())
    );
    let mut revoked = link;
    revoked.revoked_at = Some(cma_types::rfc3339_at(now()));
    assert_eq!(
        require_home_mutation(&granted, &[revoked], actor),
        Err(AccessError::Forbidden)
    );
    assert_eq!(
        require_home_mutation(
            &decision(&owner, &resource, &[]),
            &[],
            &owner.caller.subject
        ),
        Ok(())
    );
}
