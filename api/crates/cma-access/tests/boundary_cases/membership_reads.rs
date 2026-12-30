use std::{
    sync::Mutex,
    time::{Duration, SystemTime},
};

use cma_access::{
    inventory_memberships::{InventoryMembershipSource, InventoryMemberships},
    observation::{observation_memberships, HeldObservation},
    AccessDecision, CallerContext, OrganizationAuthority, OrganizationChoice,
    OrganizationMembership,
};
use cma_types::{
    resource_access::{
        AccessError, AccessPurpose, CredentialContext, CredentialSource, MembershipError,
        OrganizationRole, ResourceActor, ResourceOwner, ResourceScope, SharingIsolation,
    },
    Authorization, Caller, Capability, SandboxId, SubjectId,
};

fn caller() -> CallerContext {
    let subject = SubjectId::new("member");
    CallerContext {
        caller: Caller::new(
            subject.clone(),
            Authorization::new([Capability::UseOwnSandboxes, Capability::ReadAllSandboxes]),
        ),
        credential: CredentialContext {
            issuer: "provider".into(),
            credential_id: "original".into(),
            subject: subject.clone(),
        },
        credential_source: CredentialSource::Retained,
        actor: ResourceActor::Human { subject },
        memberships: Vec::new(),
    }
}

fn evidence(mut context: CallerContext, organization: &SubjectId) -> CallerContext {
    let now = SystemTime::now();
    context.memberships.push(
        OrganizationMembership::new(
            context.credential.clone(),
            organization.clone(),
            OrganizationRole::Viewer,
            now,
            now + Duration::from_secs(20),
        )
        .unwrap(),
    );
    context
}

struct Inventory {
    choices: Vec<OrganizationChoice>,
    checked: Mutex<Vec<String>>,
    fail_at: Mutex<Option<SubjectId>>,
}

#[async_trait::async_trait]
impl InventoryMembershipSource for Inventory {
    type Error = MembershipError;

    async fn organization_choices(
        &self,
        _: &CallerContext,
        _: Option<&str>,
    ) -> Result<Vec<OrganizationChoice>, Self::Error> {
        Ok(self.choices.clone())
    }

    async fn inventory_context(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        organization: &SubjectId,
    ) -> Result<CallerContext, Self::Error> {
        assert_eq!(credential, Some("presented"));
        match organization.as_str() {
            "removed" => Err(MembershipError::NotMember),
            "outage" => Err(MembershipError::Unavailable),
            "invalid" => {
                tokio::task::yield_now().await;
                Err(MembershipError::InvalidEvidence)
            }
            _ => {
                let mut current = evidence(context.clone(), organization);
                if organization.as_str() == "second" {
                    current.caller.authorization =
                        Authorization::new([Capability::UseOwnSandboxes]);
                }
                Ok(current)
            }
        }
    }

    fn is_not_member(error: &Self::Error) -> bool {
        *error == MembershipError::NotMember
    }

    fn require_inventory_membership(
        &self,
        context: &CallerContext,
        organization: &SubjectId,
    ) -> Result<(), Self::Error> {
        assert_eq!(&context.memberships[0].organization, organization);
        self.checked.lock().unwrap().push(organization.to_string());
        if self.fail_at.lock().unwrap().as_ref() == Some(organization) {
            return Err(MembershipError::InvalidEvidence);
        }
        Ok(())
    }
}

fn inventory(ids: impl IntoIterator<Item = String>) -> Inventory {
    Inventory {
        choices: ids
            .into_iter()
            .map(|id| OrganizationChoice {
                id: SubjectId::new(id),
                role: OrganizationRole::Viewer,
                display_name: None,
            })
            .collect(),
        checked: Mutex::new(Vec::new()),
        fail_at: Mutex::default(),
    }
}

#[tokio::test]
async fn inventory_bounds_discovery_and_keeps_explicit_refusals() {
    let caller = caller();
    let credential = Some("presented");
    let bounded = inventory((0..128).map(|index| index.to_string()));
    let listed = InventoryMemberships::load(&bounded, &caller, credential, None)
        .await
        .unwrap();
    assert_eq!(listed.ids().len(), 128);
    assert_eq!(listed.ids()[127].as_str(), "127");
    let excess = inventory((0..129).map(|index| index.to_string()));
    assert_eq!(
        InventoryMemberships::load(&excess, &caller, credential, None)
            .await
            .err(),
        Some(MembershipError::Unavailable),
    );
    assert!(excess.checked.lock().unwrap().is_empty());
    for bad in [
        String::new(),
        " leading".into(),
        "x".repeat(129),
        "é".repeat(65),
    ] {
        let id = SubjectId::new(bad);
        assert_eq!(
            InventoryMemberships::load(&bounded, &caller, credential, Some(&id))
                .await
                .err(),
            Some(MembershipError::InvalidEvidence),
        );
    }
    let removed = SubjectId::new("removed");
    assert_eq!(
        InventoryMemberships::load(&bounded, &caller, credential, Some(&removed))
            .await
            .err(),
        Some(MembershipError::NotMember),
    );
    let outage = inventory(["outage".into()]);
    assert_eq!(
        InventoryMemberships::load(&outage, &caller, credential, None)
            .await
            .err(),
        Some(MembershipError::Unavailable),
    );
}

#[tokio::test]
async fn inventory_uses_only_the_explicit_organization() {
    let service = inventory((0..129).map(|index| index.to_string()));
    let explicit = SubjectId::new("explicit");
    let memberships =
        InventoryMemberships::load(&service, &caller(), Some("presented"), Some(&explicit))
            .await
            .unwrap();
    assert_eq!(memberships.ids(), [explicit]);
    assert_eq!(*service.checked.lock().unwrap(), ["explicit"]);

    let invalid = inventory(["valid".into(), "".into()]);
    assert_eq!(
        InventoryMemberships::load(&invalid, &caller(), Some("presented"), None)
            .await
            .err(),
        Some(MembershipError::InvalidEvidence)
    );
    assert!(invalid.checked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn inventory_reads_keep_the_first_provider_refusal_in_source_order() {
    let service = inventory(["invalid".into(), "outage".into()]);
    assert_eq!(
        InventoryMemberships::load(&service, &caller(), Some("presented"), None)
            .await
            .err(),
        Some(MembershipError::InvalidEvidence)
    );
    assert!(service.checked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn inventory_exposes_only_the_intersection_of_fresh_authority() {
    let service = inventory(["second".into(), "removed".into(), "first".into()]);
    let retained = InventoryMemberships::load(&service, &caller(), Some("presented"), None)
        .await
        .unwrap();
    assert_eq!(
        retained.ids(),
        [SubjectId::new("second"), SubjectId::new("first")]
    );
    assert_eq!(
        retained.context.caller.authorization,
        Authorization::new([Capability::UseOwnSandboxes])
    );
    assert_eq!(*service.checked.lock().unwrap(), ["second", "first"]);
    retained.require(&service).unwrap();
    assert_eq!(
        *service.checked.lock().unwrap(),
        ["second", "first", "second", "first"]
    );
}

#[tokio::test]
async fn inventory_recheck_preserves_the_first_refusal_and_call_order() {
    let service = inventory(["first".into(), "second".into(), "third".into()]);
    let retained = InventoryMemberships::load(&service, &caller(), Some("presented"), None)
        .await
        .unwrap();
    *service.fail_at.lock().unwrap() = Some(SubjectId::new("second"));
    service.checked.lock().unwrap().clear();
    assert_eq!(
        retained.require(&service),
        Err(MembershipError::InvalidEvidence)
    );
    assert_eq!(*service.checked.lock().unwrap(), ["first", "second"]);

    *service.fail_at.lock().unwrap() = Some(SubjectId::new("first"));
    service.checked.lock().unwrap().clear();
    assert_eq!(
        retained.require(&service),
        Err(MembershipError::InvalidEvidence)
    );
    assert_eq!(*service.checked.lock().unwrap(), ["first"]);
}

#[derive(Clone, Copy)]
enum StreamReply {
    Current,
    ForeignCredential,
    Duplicate,
    NotMember,
    WrongOrganization,
}

#[async_trait::async_trait]
impl OrganizationAuthority for StreamReply {
    async fn organization_context(
        &self,
        request_caller: &Caller,
        credential: &str,
        organization: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        assert_eq!(request_caller.subject.as_str(), "member");
        assert_eq!(credential, "presented");
        assert_eq!(organization.as_str(), "org");
        let mut context = caller();
        context.caller.authorization = Authorization::new([Capability::UseOwnSandboxes]);
        match self {
            Self::ForeignCredential => context.credential.credential_id = "foreign".into(),
            Self::NotMember => return Err(MembershipError::NotMember),
            _ => {}
        }
        let other = SubjectId::new("other-org");
        let observed_organization = if matches!(self, Self::WrongOrganization) {
            &other
        } else {
            organization
        };
        context = evidence(context, observed_organization);
        if matches!(self, Self::Duplicate) {
            context.memberships.push(context.memberships[0].clone());
        }
        Ok(context)
    }

    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        panic!("stream never requests organization choices")
    }
}

#[derive(Debug, PartialEq, Eq)]
enum StreamError {
    Access(AccessError),
    Membership(MembershipError),
}

impl From<AccessError> for StreamError {
    fn from(error: AccessError) -> Self {
        Self::Access(error)
    }
}

impl From<MembershipError> for StreamError {
    fn from(error: MembershipError) -> Self {
        Self::Membership(error)
    }
}

#[tokio::test]
async fn stream_keeps_live_independent_authority_and_refuses_foreign_evidence() {
    let mut member = caller();
    member.caller.authorization = Authorization::new([Capability::UseOwnSandboxes]);
    let org = SubjectId::new("org");
    let observed = evidence(member.clone(), &org);
    let scope = ResourceScope {
        sandbox_id: SandboxId("sandbox".into()),
        agent_id: None,
        owner: ResourceOwner::Organization { subject: org },
        sharing_isolation: SharingIsolation::Unproved,
    };
    let held = AccessDecision::evaluate(
        &observed,
        &scope,
        &[],
        AccessPurpose::Read,
        SystemTime::now(),
    )
    .unwrap();
    for (reply, expected) in [
        (StreamReply::Current, Ok(())),
        (
            StreamReply::NotMember,
            Err(StreamError::Access(AccessError::NotFound)),
        ),
        (
            StreamReply::ForeignCredential,
            Err(StreamError::Membership(MembershipError::Unavailable)),
        ),
        (
            StreamReply::Duplicate,
            Err(StreamError::Membership(MembershipError::Unavailable)),
        ),
        (
            StreamReply::WrongOrganization,
            Err(StreamError::Membership(MembershipError::Unavailable)),
        ),
    ] {
        let result = observation_memberships::<StreamError>(
            &reply,
            HeldObservation {
                decision: &held,
                binding: false,
                scope: || Ok(scope.clone()),
                shares: &[],
            },
            &member,
            Some("presented"),
        )
        .await;
        assert_eq!(result, expected);
    }
    let independent = caller();
    let held = AccessDecision::evaluate(
        &independent,
        &scope,
        &[],
        AccessPurpose::Read,
        SystemTime::now(),
    )
    .unwrap();
    let result = observation_memberships::<StreamError>(
        &StreamReply::NotMember,
        HeldObservation {
            decision: &held,
            binding: false,
            scope: || Ok(scope.clone()),
            shares: &[],
        },
        &independent,
        None,
    )
    .await;
    assert_eq!(result, Ok(()));
}

#[test]
fn organization_choices_preserve_the_wire_fields() {
    for (role, label, display_name) in [
        (OrganizationRole::Admin, "admin", Some("Team")),
        (OrganizationRole::Member, "member", None),
        (OrganizationRole::Viewer, "viewer", Some("Guests")),
    ] {
        let choice = OrganizationChoice {
            id: SubjectId::new("org"),
            role,
            display_name: display_name.map(str::to_owned),
        };
        assert_eq!(
            serde_json::to_value(&choice).unwrap(),
            serde_json::json!({"id": "org", "role": label, "display_name": display_name})
        );
    }
}

#[tokio::test(start_paused = true)]
async fn stream_refresh_checks_legacy_and_accepted_link_organizations_once_in_order() {
    use cma_types::resource_access::{
        AgentShareAudience, AgentShareLink, ResourceSelector, ResourceShare, ShareMode,
    };
    use cma_types::AgentId;

    struct Recorded {
        checked: Mutex<Vec<String>>,
        deny_at: Option<&'static str>,
        unavailable_at: Option<&'static str>,
        expire_held: bool,
    }

    #[async_trait::async_trait]
    impl OrganizationAuthority for Recorded {
        async fn organization_context(
            &self,
            caller: &Caller,
            credential: &str,
            organization: &SubjectId,
        ) -> Result<CallerContext, MembershipError> {
            assert_eq!(caller.subject.as_str(), "member");
            assert_eq!(credential, "presented");
            self.checked.lock().unwrap().push(organization.to_string());
            if self.unavailable_at == Some(organization.as_str()) {
                return Err(MembershipError::Unavailable);
            }
            if self.expire_held && organization.as_str() == "z-legacy" {
                tokio::time::advance(Duration::from_secs(20)).await;
            }
            let mut context = self::caller();
            context.caller.authorization = if self.deny_at == Some(organization.as_str()) {
                Authorization::none()
            } else {
                Authorization::new([Capability::UseOwnSandboxes])
            };
            Ok(evidence(context, organization))
        }

        async fn organization_choices(
            &self,
            _: &Caller,
            _: &str,
        ) -> Result<Vec<OrganizationChoice>, MembershipError> {
            panic!("stream never requests organization choices")
        }
    }

    let mut context = caller();
    context.caller.authorization = Authorization::new([Capability::UseOwnSandboxes]);
    let retained = evidence(context.clone(), &SubjectId::new("z-legacy"));
    let agent_id = AgentId("agent".into());
    let owner = SubjectId::new("owner");
    let scope = ResourceScope {
        sandbox_id: SandboxId("sandbox".into()),
        agent_id: Some(agent_id.clone()),
        owner: ResourceOwner::Person {
            subject: owner.clone(),
        },
        sharing_isolation: SharingIsolation::Unproved,
    };
    let legacy = ResourceShare {
        id: "legacy".into(),
        owner: scope.owner.clone(),
        selector: ResourceSelector::Agent { agent_id },
        target_org_id: SubjectId::new("z-legacy"),
        link: None,
        mode: ShareMode::View,
        issuer_actor: ResourceActor::Human { subject: owner },
        created_at: cma_types::rfc3339_at(SystemTime::now()),
        revoked_at: None,
        revision: 1,
    };
    let mut link = legacy.clone();
    link.id = "link".into();
    link.target_org_id = SubjectId::new("");
    link.link = Some(AgentShareLink {
        audience: AgentShareAudience::Organization {
            organization_id: SubjectId::new("a-link"),
        },
        token_sha256: "a".repeat(64),
        accepted_subjects: vec![context.caller.subject.clone()],
    });
    let mut refused = link.clone();
    refused.id = "refused".into();
    let rejected_link = refused.link.as_mut().unwrap();
    rejected_link.accepted_subjects.clear();
    rejected_link.audience = AgentShareAudience::Organization {
        organization_id: SubjectId::new("never-observed"),
    };

    let held = AccessDecision::evaluate(
        &retained,
        &scope,
        std::slice::from_ref(&legacy),
        AccessPurpose::Read,
        SystemTime::now(),
    )
    .unwrap();
    let shares = [legacy, link.clone(), refused, link];
    for (deny_at, unavailable_at, expire_held, expected) in [
        (None, None, false, Ok(())),
        (
            Some("a-link"),
            None,
            false,
            Err(StreamError::Access(AccessError::NotFound)),
        ),
        (
            Some("z-legacy"),
            None,
            false,
            Err(StreamError::Access(AccessError::NotFound)),
        ),
        (None, Some("a-link"), false, Ok(())),
        (
            Some("z-legacy"),
            Some("a-link"),
            false,
            Err(StreamError::Membership(MembershipError::Unavailable)),
        ),
        (
            None,
            None,
            true,
            Err(StreamError::Access(AccessError::RevalidationRequired)),
        ),
    ] {
        let provider = Recorded {
            checked: Mutex::default(),
            deny_at,
            unavailable_at,
            expire_held,
        };
        let result = observation_memberships::<StreamError>(
            &provider,
            HeldObservation {
                decision: &held,
                binding: false,
                scope: || Ok(scope.clone()),
                shares: &shares,
            },
            &context,
            Some("presented"),
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(*provider.checked.lock().unwrap(), ["a-link", "z-legacy"]);
    }
}
