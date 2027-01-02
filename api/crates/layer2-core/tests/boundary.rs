use std::sync::Arc;

use layer2_core::{
    account_deletion::{AccountDeletionError, AccountStanding},
    resource_access::{
        AccessError, CallerContext, CredentialContext, CredentialSource, MembershipError,
        OrganizationAuthority, OrganizationChoice, ResourceAccessError, ResourceAccessService,
        ResourceActor,
    },
    sandbox::{
        agent_attachments::{
            AgentAttachment, AgentAttachmentService, AttachmentError, AttachmentMetadata,
            AttachmentWriter,
        },
        InMemorySandboxStore, Sandbox,
    },
    AgentId, Authorization, Caller, Capability, LaunchId, SubjectId,
};

#[path = "boundary/attachment_authority.rs"]
mod attachment_authority;

#[test]
fn artifact_store_failure_preserves_resource_access_error() {
    use cma_documents::agent_artifacts::ArtifactStoreFailure as Source;
    use layer2_core::resource_access::ResourceAccessStoreError as Target;

    for (failure, expected) in [
        (Source::NotFound, Target::NotFound),
        (Source::Conflict, Target::Conflict),
        (Source::Corrupt, Target::Corrupt),
        (Source::Unavailable, Target::Unavailable),
        (Source::Capacity, Target::Capacity),
        (Source::Invalid, Target::Invalid),
        (Source::IdempotencyConflict, Target::IdempotencyConflict),
    ] {
        assert_eq!(Target::from(failure), expected);
    }
}

struct DeletingAccount;

#[async_trait::async_trait]
impl AccountStanding for DeletingAccount {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        Ok(true)
    }
}

struct NoOrganizations;

#[async_trait::async_trait]
impl OrganizationAuthority for NoOrganizations {
    async fn organization_context(
        &self,
        _: &Caller,
        _: &str,
        _: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        panic!("unexpected organization lookup")
    }

    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        panic!("unexpected organization lookup")
    }
}

struct NoUpload;

#[async_trait::async_trait]
impl AttachmentWriter for NoUpload {
    async fn write(
        &self,
        _: &Sandbox,
        _: &AgentAttachment,
        _: Vec<u8>,
    ) -> Result<AgentAttachment, AttachmentError> {
        panic!("unexpected upload")
    }
}

fn personal_context(subject: &str) -> CallerContext {
    let subject = SubjectId::new(subject);
    CallerContext {
        credential_source: CredentialSource::Retained,
        caller: Caller::new(
            subject.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        ),
        credential: CredentialContext {
            issuer: "test-issuer".into(),
            subject: subject.clone(),
            credential_id: "test-credential".into(),
        },
        actor: ResourceActor::Human { subject },
        memberships: vec![],
    }
}

#[tokio::test]
async fn attachment_authority_keeps_context_refusals_ahead_of_home_write_authority() {
    let access = ResourceAccessService::new(
        Arc::new(InMemorySandboxStore::default()),
        Arc::new(NoOrganizations),
    )
    .with_account_standing(Arc::new(DeletingAccount));
    let service = AgentAttachmentService::with_writer(Arc::new(access), Arc::new(NoUpload));
    let context = personal_context("owner");
    let caller = &context.caller;
    let subject = caller.subject.clone();
    let id = AgentId("agent".into());
    let metadata = || AttachmentMetadata {
        key: "upload",
        name: "note.txt",
        media_type: "text/plain",
    };

    // With a valid principal, the account refusal wins over the missing Agent.
    for actor in [
        context.actor.clone(),
        ResourceActor::Api {
            subject: subject.clone(),
            delegation_id: None,
        },
    ] {
        let current = CallerContext {
            actor,
            ..context.clone()
        };
        assert!(matches!(
            service.authorize_runtime_upload(&current, None, &id).await,
            Err(AttachmentError::Access(
                ResourceAccessError::AccountDeletionInProgress
            ))
        ));
    }
    assert!(matches!(
        service.admit(caller, None, None, &id, metadata()).await,
        Err(AttachmentError::Access(
            ResourceAccessError::AccountDeletionInProgress
        ))
    ));

    let mut invalid = context.clone();
    invalid.credential.credential_id.clear();
    let mut trigger = context.clone();
    trigger.actor = ResourceActor::Trigger {
        subject: subject.clone(),
        launch_id: LaunchId("launch".into()),
    };
    let mut delegated = context.clone();
    delegated.actor = ResourceActor::Api {
        subject,
        delegation_id: Some("grant".into()),
    };
    delegated.credential_source = CredentialSource::delegated("grant");
    assert!(trigger.validate_principal());
    assert!(delegated.validate_principal());
    for refused in [invalid, trigger, delegated] {
        assert!(matches!(
            service.authorize_runtime_upload(&refused, None, &id).await,
            Err(AttachmentError::Access(ResourceAccessError::Access(
                AccessError::NotFound
            )))
        ));
    }

    let other = Caller::new(SubjectId("other".into()), caller.authorization.clone());
    let same_subject_without_authority = Caller::new(caller.subject.clone(), Authorization::none());
    for mismatched in [&other, &same_subject_without_authority] {
        assert!(matches!(
            service
                .admit(mismatched, Some(&context), None, &id, metadata())
                .await,
            Err(AttachmentError::Access(ResourceAccessError::Access(
                AccessError::NotFound
            )))
        ));
    }
    assert!(matches!(
        service
            .admit(
                &other,
                Some(&context),
                None,
                &id,
                AttachmentMetadata {
                    name: "",
                    ..metadata()
                }
            )
            .await,
        Err(AttachmentError::Invalid)
    ));
}

#[path = "boundary/checkpoint_turn.rs"]
mod checkpoint_turn;

#[path = "boundary/checkpoint_receipt.rs"]
mod checkpoint_receipt;

mod placement_edges;

#[path = "boundary/command_funding.rs"]
mod command_funding;
#[path = "boundary/command_lease.rs"]
mod command_lease;
#[path = "boundary/open_send.rs"]
mod open_send;
#[path = "boundary/prompt_start.rs"]
mod prompt_start;
#[path = "boundary/queued_input_facts.rs"]
mod queued_input_facts;
#[path = "boundary/retirement_debt.rs"]
mod retirement_debt;

#[path = "boundary/prepared_lineage.rs"]
mod prepared_lineage;

#[test]
fn legacy_agent_access_service_selection_keeps_invalid_error() {
    use layer2_core::sandbox::agent_access::{validate_access_services, AgentAccessError};

    assert_eq!(
        validate_access_services(&["source-control".into(), "service_2".into()]),
        Ok(()),
    );
    assert_eq!(
        validate_access_services(&[]),
        Err(AgentAccessError::Invalid)
    );
    assert_eq!(
        validate_access_services(&["source-control".into(), "bad/slash".into()]),
        Err(AgentAccessError::Invalid),
    );
}

#[path = "boundary/prepared_home_equality.rs"]
mod prepared_home_equality;

#[path = "boundary/home_validation.rs"]
mod home_validation;

#[path = "boundary/runtime_history.rs"]
mod runtime_history;
