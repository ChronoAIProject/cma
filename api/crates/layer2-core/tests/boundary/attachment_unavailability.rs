use super::{
    accept_link, assert_forbidden, metadata, personal_context, ready_agent_store,
    AdminOrganization, NoOrganizations, NoUpload,
};
use layer2_core::{
    account_deletion::{AccountDeletionError, AccountStanding},
    resource_access::{
        AccessError, CallerContext, MembershipError, OrganizationAuthority, OrganizationChoice,
        ResourceAccessError, ResourceAccessService, ResourceAccessSnapshot, ResourceAccessStore,
        ResourceAccessStoreError, ResourceSelector, ResourceShare, ResourceShareStore,
        ResourceTarget, ShareChange, ShareCommand, ShareMode, ShareMutation, ShareMutationReceipt,
    },
    sandbox::{
        agent_attachments::{AgentAttachmentService, AttachmentError, AttachmentMetadata},
        store::{AgentStore, PageRequest, WorktreeStore},
        AgentListQuery, InMemorySandboxStore, OwnerSandboxQuery, WorktreeStatus,
    },
    AgentId, Authorization, Caller, Capability, SandboxId, SubjectId,
};
use std::{
    future::{poll_fn, Future},
    pin::pin,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Poll, Waker},
};

#[derive(Default)]
struct ReadGate {
    entered: AtomicBool,
    released: AtomicBool,
    exited: AtomicBool,
}

struct ReadWait<'a>(&'a AtomicBool);

impl Drop for ReadWait<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl ReadGate {
    async fn wait(&self) {
        assert!(!self.entered.swap(true, Ordering::SeqCst));
        // A future may be dropped while blocked without ever seeing release.
        let _wait = ReadWait(&self.exited);
        // Tests poll the public future after each release.
        poll_fn(|_| {
            if self.released.load(Ordering::SeqCst) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
    }

    fn entered(&self) -> bool {
        self.entered.load(Ordering::SeqCst)
    }

    fn exited(&self) -> bool {
        self.exited.load(Ordering::SeqCst)
    }

    fn release(&self) {
        assert!(self.entered());
        self.released.store(true, Ordering::SeqCst);
    }
}

struct UnavailableStanding {
    allowed_reads: usize,
    reads: AtomicUsize,
    opening: Option<Arc<ReadGate>>,
}

#[async_trait::async_trait]
impl AccountStanding for UnavailableStanding {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        assert_eq!(subject.as_str(), "owner");
        let read = self.reads.fetch_add(1, Ordering::SeqCst);
        if read == 0 {
            if let Some(opening) = &self.opening {
                opening.wait().await;
            }
        }
        if read < self.allowed_reads {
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
        opening: None,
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
    pause: Option<(usize, Arc<ReadGate>)>,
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
        if let Some((at, gate)) = &self.pause {
            if read == *at {
                gate.wait().await;
            }
        }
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
                pause: None,
            });
            let standing = Arc::new(UnavailableStanding {
                allowed_reads: 1,
                reads: AtomicUsize::new(0),
                opening: None,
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

#[tokio::test]
async fn attachment_waits_for_opening_standing_before_fetching_snapshot() {
    for (contextual, runtime) in [(false, false), (true, false), (true, true)] {
        let (store, id) = ready_agent_store().await;
        let snapshots = Arc::new(RecheckSnapshots {
            store,
            refuse_recheck: false,
            reads: AtomicUsize::new(0),
            pause: None,
        });
        let opening = Arc::new(ReadGate::default());
        let standing = Arc::new(UnavailableStanding {
            allowed_reads: 0,
            reads: AtomicUsize::new(0),
            opening: Some(opening.clone()),
        });
        let access = ResourceAccessService::new(snapshots.clone(), Arc::new(NoOrganizations))
            .with_account_standing(standing.clone());
        let service = AgentAttachmentService::with_writer(Arc::new(access), Arc::new(NoUpload));
        let owner = personal_context("owner");
        let mut run = pin!(async {
            if runtime {
                service.authorize_runtime_upload(&owner, None, &id).await
            } else {
                service
                    .admit(
                        &owner.caller,
                        contextual.then_some(&owner),
                        None,
                        &id,
                        metadata(),
                    )
                    .await
                    .map(|_| ())
            }
        });
        let mut task = Context::from_waker(Waker::noop());

        assert!(run.as_mut().poll(&mut task).is_pending());
        assert!(opening.entered());
        assert!(!opening.exited());
        assert_eq!(snapshots.reads.load(Ordering::SeqCst), 0);
        opening.release();
        assert!(matches!(
            run.as_mut().poll(&mut task),
            Poll::Ready(Err(AttachmentError::Access(ResourceAccessError::Store(
                ResourceAccessStoreError::Unavailable
            ))))
        ));
        assert!(opening.exited());
        assert_eq!(snapshots.reads.load(Ordering::SeqCst), 0);
        assert_eq!(standing.reads.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn runtime_attachment_refusal_never_starts_recheck_snapshot() {
    let (store, id) = ready_agent_store().await;
    let recheck = Arc::new(ReadGate::default());
    let snapshots = Arc::new(RecheckSnapshots {
        store,
        refuse_recheck: false,
        reads: AtomicUsize::new(0),
        pause: Some((1, recheck.clone())),
    });
    let access = ResourceAccessService::new(snapshots.clone(), Arc::new(NoOrganizations));
    let service = AgentAttachmentService::with_writer(Arc::new(access), Arc::new(NoUpload));
    let mut operator = personal_context("operator");
    operator.caller.authorization = Authorization::new([Capability::ControlAnySandbox]);
    let mut run = pin!(service.authorize_runtime_upload(&operator, None, &id));
    let mut task = Context::from_waker(Waker::noop());

    assert!(matches!(
        run.as_mut().poll(&mut task),
        Poll::Ready(Err(AttachmentError::Access(ResourceAccessError::Access(
            AccessError::Forbidden
        ))))
    ));
    assert_eq!(snapshots.reads.load(Ordering::SeqCst), 1);
    assert!(!recheck.entered());
}

struct PendingOrganization(ReadGate);

#[async_trait::async_trait]
impl OrganizationAuthority for PendingOrganization {
    async fn organization_context(
        &self,
        caller: &Caller,
        credential: &str,
        organization: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        assert_eq!(caller.subject.as_str(), "recipient");
        assert_eq!(credential, "fixture-credential");
        assert_eq!(organization.as_str(), "org");
        self.0.wait().await;
        Err(MembershipError::Unavailable)
    }

    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        panic!("unexpected organization choices")
    }
}

#[derive(Default)]
struct PendingRecheckStanding {
    caller: ReadGate,
    caller_reads: AtomicUsize,
    owner: ReadGate,
    owner_reads: AtomicUsize,
}

#[async_trait::async_trait]
impl AccountStanding for PendingRecheckStanding {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        // The contextual path checks caller standing before and after its
        // opening evidence. It checks distinct owner standing before admission.
        let (reads, recheck_at, gate) = match subject.as_str() {
            "recipient" => (&self.caller_reads, 2, &self.caller),
            "owner" => (&self.owner_reads, 1, &self.owner),
            _ => panic!("unexpected account standing subject"),
        };
        if reads.fetch_add(1, Ordering::SeqCst) == recheck_at {
            gate.wait().await;
        }
        Ok(false)
    }
}

#[tokio::test]
async fn runtime_attachment_waits_for_membership_then_overlaps_all_recheck_reads() {
    #[derive(Clone, Copy)]
    enum RecheckEnd {
        SnapshotLast,
        CallerLast,
        OwnerLast,
        Downgrade,
        Cancel,
    }

    for end in [
        RecheckEnd::SnapshotLast,
        RecheckEnd::CallerLast,
        RecheckEnd::OwnerLast,
        RecheckEnd::Downgrade,
        RecheckEnd::Cancel,
    ] {
        let (store, id) = ready_agent_store().await;
        let setup = Arc::new(ResourceAccessService::new(
            store.clone(),
            Arc::new(AdminOrganization),
        ));
        let owner = personal_context("owner");
        let recipient = personal_context("recipient");
        let credential = Some("fixture-credential");
        setup
            .change_share(
                &owner,
                credential,
                ShareCommand {
                    selector: ResourceSelector::Sandbox {
                        sandbox_id: SandboxId("sbx_attachment".into()),
                    },
                    change: ShareChange::Create {
                        target_org_id: SubjectId::new("org"),
                        mode: ShareMode::OrgRoles,
                    },
                    expected_share_revision: None,
                    idempotency_key: "organization-grant".into(),
                },
            )
            .await
            .unwrap();
        let link = accept_link(
            &setup,
            &id,
            &recipient,
            ShareMode::ViewWrite,
            &"a".repeat(64),
            "public-write-link",
        )
        .await;

        let fallback = AgentAttachmentService::with_writer(setup.clone(), Arc::new(NoUpload));
        assert!(matches!(
            fallback
                .admit(&recipient.caller, None, credential, &id, metadata())
                .await,
            Err(AttachmentError::Access(ResourceAccessError::Access(
                AccessError::NotFound
            )))
        ));

        let snapshot = Arc::new(ReadGate::default());
        let snapshots = Arc::new(RecheckSnapshots {
            store,
            refuse_recheck: false,
            reads: AtomicUsize::new(0),
            pause: Some((2, snapshot.clone())),
        });
        let membership = Arc::new(PendingOrganization(ReadGate::default()));
        let standing = Arc::new(PendingRecheckStanding::default());
        let access = ResourceAccessService::new(snapshots.clone(), membership.clone())
            .with_account_standing(standing.clone());
        let service = AgentAttachmentService::with_writer(Arc::new(access), Arc::new(NoUpload));
        let mut run = Box::pin(service.authorize_runtime_upload(&recipient, credential, &id));
        let mut task = Context::from_waker(Waker::noop());

        assert!(run.as_mut().poll(&mut task).is_pending());
        assert!(membership.0.entered());
        assert!(!membership.0.exited());
        assert_eq!(snapshots.reads.load(Ordering::SeqCst), 1);
        assert_eq!(standing.caller_reads.load(Ordering::SeqCst), 1);
        assert_eq!(standing.owner_reads.load(Ordering::SeqCst), 0);
        membership.0.release();

        assert!(run.as_mut().poll(&mut task).is_pending());
        assert!(membership.0.exited());
        let snapshot = snapshot.as_ref();
        let caller = &standing.caller;
        let owner_standing = &standing.owner;
        let rechecks = [snapshot, caller, owner_standing];
        assert!(rechecks.iter().all(|gate| gate.entered()));
        assert!(rechecks.iter().all(|gate| !gate.exited()));
        assert_eq!(snapshots.reads.load(Ordering::SeqCst), 3);
        assert_eq!(standing.caller_reads.load(Ordering::SeqCst), 3);
        assert_eq!(standing.owner_reads.load(Ordering::SeqCst), 2);

        let (last, first) = match end {
            RecheckEnd::SnapshotLast => (snapshot, [caller, owner_standing]),
            RecheckEnd::CallerLast => (caller, [snapshot, owner_standing]),
            RecheckEnd::OwnerLast | RecheckEnd::Downgrade => (owner_standing, [snapshot, caller]),
            RecheckEnd::Cancel => {
                drop(run);
                assert!(rechecks.iter().all(|gate| gate.exited()));
                continue;
            }
        };

        let downgrade = matches!(end, RecheckEnd::Downgrade);
        if downgrade {
            setup
                .change_share(
                    &owner,
                    None,
                    ShareCommand {
                        selector: ResourceSelector::Agent {
                            agent_id: id.clone(),
                        },
                        change: ShareChange::SetMode {
                            share_id: link.id,
                            mode: ShareMode::View,
                        },
                        expected_share_revision: Some(link.revision),
                        idempotency_key: "downgrade-during-recheck".into(),
                    },
                )
                .await
                .unwrap();
        }
        for gate in first {
            gate.release();
        }
        assert!(run.as_mut().poll(&mut task).is_pending());
        assert!(first.iter().all(|gate| gate.exited()));
        assert!(!last.exited());
        last.release();

        let result = run.as_mut().poll(&mut task);
        assert!(last.exited());
        if downgrade {
            assert!(matches!(
                result,
                Poll::Ready(Err(AttachmentError::Access(ResourceAccessError::Store(
                    ResourceAccessStoreError::Conflict
                ))))
            ));
        } else {
            assert!(matches!(result, Poll::Ready(Ok(()))));
        }
    }
}
