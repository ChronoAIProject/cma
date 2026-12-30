use cma_access::{AccessDecision, CallerContext};
use cma_types::resource_access::*;
use cma_types::{Authorization, Caller, Capability, SandboxId, SubjectId};
use std::time::{Duration, SystemTime};

fn read_context(expires_at: SystemTime) -> CallerContext {
    let subject = SubjectId::new("owner");
    CallerContext {
        credential_source: CredentialSource::RequestBoundRead { expires_at },
        caller: Caller::new(
            subject.clone(),
            Authorization::new([
                Capability::UseOwnSandboxes,
                Capability::CreateSandbox,
                Capability::DeleteOwnSandbox,
                Capability::ControlAnySandbox,
            ]),
        ),
        credential: CredentialContext {
            issuer: "provider".into(),
            subject: subject.clone(),
            credential_id: "exact-read".into(),
        },
        actor: ResourceActor::Api {
            subject,
            delegation_id: None,
        },
        memberships: vec![],
    }
}

#[tokio::test]
async fn short_read_authority_never_inherits_owner_write_capabilities_or_unbounded_lifetime() {
    let now = SystemTime::now();
    let context = read_context(now + Duration::from_secs(30));
    let scope = ResourceScope {
        sandbox_id: SandboxId("sandbox".into()),
        agent_id: None,
        owner: ResourceOwner::Person {
            subject: context.caller.subject.clone(),
        },
        sharing_isolation: SharingIsolation::Unproved,
    };
    let read = AccessDecision::evaluate(&context, &scope, &[], AccessPurpose::Read, now).unwrap();
    assert!(read.allows(ResourceCapability::ViewDetails));
    assert!(read.allows(ResourceCapability::ViewHistory));
    assert!(read
        .revalidation_deadline(ResourceCapability::ViewHistory)
        .is_some());
    for capability in [
        ResourceCapability::Interact,
        ResourceCapability::ResolveApproval,
        ResourceCapability::OperateAgent,
        ResourceCapability::ManageSandbox,
        ResourceCapability::ManageSharing,
        ResourceCapability::ManageBridge,
        ResourceCapability::ViewFiles,
        ResourceCapability::ViewArtifacts,
    ] {
        assert!(!read.allows(capability), "{capability:?}");
    }
    let mutation = AccessDecision::evaluate(
        &context,
        &scope,
        &[],
        AccessPurpose::Mutation { started_at: now },
        now,
    )
    .unwrap();
    assert!(mutation.capabilities().next().is_none());
    let at_expiry = AccessDecision::evaluate(
        &context,
        &scope,
        &[],
        AccessPurpose::Read,
        now + Duration::from_secs(30),
    )
    .unwrap();
    assert!(at_expiry.capabilities().next().is_none());
    let expired = AccessDecision::evaluate(
        &context,
        &scope,
        &[],
        AccessPurpose::Read,
        now + Duration::from_secs(31),
    )
    .unwrap();
    assert!(expired.capabilities().next().is_none());
    let expired_context = read_context(now - Duration::from_secs(1));
    assert!(!expired_context.validate_principal());
    let mut no_grant = read_context(now + Duration::from_secs(30));
    no_grant.caller.authorization = Authorization::none();
    let hidden =
        AccessDecision::evaluate(&no_grant, &scope, &[], AccessPurpose::Read, now).unwrap();
    assert_eq!(
        hidden.require(ResourceCapability::ViewHistory),
        Err(AccessError::NotFound)
    );
}

#[tokio::test(start_paused = true)]
async fn credential_deadline_retains_only_expiring_custody_and_falls_back_at_expiry() {
    let wall = SystemTime::now();
    let expired = wall - Duration::from_secs(1);
    let future = wall + Duration::from_secs(60);
    let clock = tokio::time::Instant::now();
    let mut context = read_context(expired);
    assert_eq!(context.credential_deadline(), Some(clock));
    context.credential_source = CredentialSource::Independent {
        expires_at: Some(expired),
    };
    assert_eq!(context.credential_deadline(), Some(clock));
    for source in [
        CredentialSource::Independent { expires_at: None },
        CredentialSource::Retained,
        CredentialSource::Binding,
        CredentialSource::delegated("delegated"),
        CredentialSource::IdentityProxy {
            grant_digest: [7; 32],
        },
    ] {
        context.credential_source = source;
        assert_eq!(context.credential_deadline(), None);
    }
    context.credential_source = CredentialSource::Independent {
        expires_at: Some(future),
    };
    let deadline = context.credential_deadline().unwrap();
    assert!(deadline > clock && deadline <= clock + Duration::from_secs(61));
}
