use super::{
    assert_forbidden, metadata, personal_context, ready_agent_store, NoOrganizations, NoUpload,
};
use layer2_core::{
    account_deletion::{AccountDeletionError, AccountStanding},
    resource_access::{
        AccessError, ResourceAccessError, ResourceAccessService, ResourceAccessSnapshot,
        ResourceAccessStore, ResourceAccessStoreError, ResourceShare, ResourceShareStore,
        ResourceTarget, ShareMutation, ShareMutationReceipt,
    },
    sandbox::{
        agent_attachments::{AgentAttachmentService, AttachmentError, AttachmentMetadata},
        store::{AgentStore, PageRequest, WorktreeStore},
        AgentListQuery, InMemorySandboxStore, OwnerSandboxQuery, WorktreeStatus,
    },
    AgentId, Authorization, Capability, SubjectId,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

struct UnavailableStanding {
    allowed_reads: usize,
    reads: AtomicUsize,
}

#[async_trait::async_trait]
impl AccountStanding for UnavailableStanding {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        assert_eq!(subject.as_str(), "owner");
        if self.reads.fetch_add(1, Ordering::SeqCst) < self.allowed_reads {
            Ok(false)
        } else {
            Err(AccountDeletionError::Unavailable)
        }
    }
}

#[tokio::test]
async fn attachment_opening_standing_unavailability_precedes_missing_agent() {
    let standing = Arc::new(UnavailableStanding {
        allowed_reads: 0,
        reads: AtomicUsize::new(0),
    });
    let access = ResourceAccessService::new(
        Arc::new(InMemorySandboxStore::default()),
        Arc::new(NoOrganizations),
    )
    .with_account_standing(standing.clone());
    let service = AgentAttachmentService::with_writer(Arc::new(access), Arc::new(NoUpload));
    let owner = personal_context("owner");
    let id = AgentId("missing".into());

    assert!(matches!(
        service
            .admit(
                &owner.caller,
                Some(&owner),
                None,
                &id,
                AttachmentMetadata {
                    name: "",
                    ..metadata()
                },
            )
            .await,
        Err(AttachmentError::Invalid)
    ));

    let mut invalid = owner.clone();
    invalid.credential.credential_id.clear();
    assert!(matches!(
        service.authorize_runtime_upload(&invalid, None, &id).await,
        Err(AttachmentError::Access(ResourceAccessError::Access(
            AccessError::NotFound
        )))
    ));
    assert_eq!(standing.reads.load(Ordering::SeqCst), 0);

    for context in [None, Some(&owner)] {
        assert!(matches!(
            service
                .admit(&owner.caller, context, None, &id, metadata())
                .await,
            Err(AttachmentError::Access(ResourceAccessError::Store(
                ResourceAccessStoreError::Unavailable
            )))
        ));
    }
    assert!(matches!(
        service.authorize_runtime_upload(&owner, None, &id).await,
        Err(AttachmentError::Access(ResourceAccessError::Store(
            ResourceAccessStoreError::Unavailable
        )))
    ));
    assert_eq!(standing.reads.load(Ordering::SeqCst), 3);
}

struct RecheckSnapshots {
    store: Arc<InMemorySandboxStore>,
    refuse_recheck: bool,
    reads: AtomicUsize,
}

#[async_trait::async_trait]
impl ResourceAccessStore for RecheckSnapshots {
    async fn organization_sandboxes(
        &self,
        _: &SubjectId,
        _: &OwnerSandboxQuery,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        panic!("unexpected organization inventory")
    }

    async fn shared_sandboxes(
        &self,
        _: &SubjectId,
        _: &[SubjectId],
        _: &OwnerSandboxQuery,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        panic!("unexpected shared inventory")
    }

    async fn organization_agents(
        &self,
        _: &SubjectId,
        _: &AgentListQuery,
        _: &PageRequest,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        panic!("unexpected Agent inventory")
    }

    async fn resource_access_snapshot(
        &self,
        target: &ResourceTarget,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessStoreError> {
        let read = self.reads.fetch_add(1, Ordering::SeqCst);
        if read != 0 && self.refuse_recheck {
            return Err(ResourceAccessStoreError::NotFound);
        }
        self.store.resource_access_snapshot(target).await
    }
}

#[async_trait::async_trait]
impl ResourceShareStore for RecheckSnapshots {
    async fn share_mutation_receipt(
        &self,
        _: &str,
    ) -> Result<Option<ShareMutationReceipt>, ResourceAccessStoreError> {
        panic!("unexpected share receipt")
    }

    async fn mutate_share(
        &self,
        _: ShareMutation,
    ) -> Result<ShareMutationReceipt, ResourceAccessStoreError> {
        panic!("unexpected share mutation")
    }

    async fn resource_share(
        &self,
        _: &str,
    ) -> Result<Option<ResourceShare>, ResourceAccessStoreError> {
        panic!("unexpected share read")
    }
}

#[tokio::test]
async fn attachment_recheck_keeps_snapshot_error_before_standing_unavailability() {
    for runtime_authorization in [false, true] {
        for (refuse_recheck, expected) in [
            (false, ResourceAccessStoreError::Unavailable),
            (true, ResourceAccessStoreError::NotFound),
        ] {
            let (store, id) = ready_agent_store().await;
            let snapshots = Arc::new(RecheckSnapshots {
                store,
                refuse_recheck,
                reads: AtomicUsize::new(0),
            });
            let standing = Arc::new(UnavailableStanding {
                allowed_reads: 1,
                reads: AtomicUsize::new(0),
            });
            let access = ResourceAccessService::new(snapshots.clone(), Arc::new(NoOrganizations))
                .with_account_standing(standing.clone());
            let service = AgentAttachmentService::with_writer(Arc::new(access), Arc::new(NoUpload));
            let owner = personal_context("owner");

            // A failed current snapshot wins over the concurrent standing
            // error. A successful snapshot still requires standing to pass.
            let result = if runtime_authorization {
                service.authorize_runtime_upload(&owner, None, &id).await
            } else {
                let admission = service
                    .admit(&owner.caller, Some(&owner), None, &id, metadata())
                    .await
                    .unwrap();
                service
                    .upload(admission, b"note".to_vec())
                    .await
                    .map(|_| ())
            };
            assert!(matches!(
                result,
                Err(AttachmentError::Access(ResourceAccessError::Store(error)))
                    if error == expected
            ));
            assert_eq!(snapshots.reads.load(Ordering::SeqCst), 2);
            assert_eq!(standing.reads.load(Ordering::SeqCst), 2);
        }
    }
}

#[tokio::test]
async fn attachment_write_authority_precedes_environment_unavailability() {
    let (store, id) = ready_agent_store().await;
    let access = ResourceAccessService::new(store.clone(), Arc::new(NoOrganizations));
    let service = AgentAttachmentService::with_writer(Arc::new(access), Arc::new(NoUpload));
    let owner = personal_context("owner");
    let held = service
        .admit(&owner.caller, Some(&owner), None, &id, metadata())
        .await
        .unwrap();

    let agent = store.get_agent(&id).await.unwrap().unwrap();
    let mut worktree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let revision = worktree.revision;
    worktree.transition(WorktreeStatus::Removing).unwrap();
    store.save_worktree(revision, worktree).await.unwrap();

    for context in [None, Some(&owner)] {
        assert!(matches!(
            service
                .admit(&owner.caller, context, None, &id, metadata())
                .await,
            Err(AttachmentError::NotReady)
        ));
    }
    assert!(matches!(
        service.upload(held, b"note".to_vec()).await,
        Err(AttachmentError::NotReady)
    ));
    // The runtime relay's authority-only entry point retains its own contract.
    service
        .authorize_runtime_upload(&owner, None, &id)
        .await
        .unwrap();

    let mut operator = personal_context("operator");
    operator.caller.authorization = Authorization::new([Capability::ControlAnySandbox]);
    assert_forbidden(&service, &operator, None, &id).await;
}
