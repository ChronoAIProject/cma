use super::{personal_context, NoOrganizations, NoUpload};
use layer2_core::{
    account_deletion::{AccountDeletionError, AccountStanding},
    profiles::{
        AgentProfileContent, AgentProfileSnapshot, AgentProvider, ModelAccess, PermissionLevel,
        SandboxProfileContent, SandboxProfileSnapshot, ThinkingEffort, WorkspaceLocation,
        WorkspaceProfileContent, WorkspaceProfileSnapshot,
    },
    resource_access::{
        AccessError, AccessPurpose, AgentShareAudience, CallerContext, CreateAgentShareLink,
        CredentialSource, MembershipError, OrganizationAuthority, OrganizationChoice,
        OrganizationMembership, OrganizationRole, ResourceAccessError, ResourceAccessService,
        ResourceAccessStoreError, ResourceCapability, ResourceSelector, ResourceShare,
        ResourceTarget, ShareChange, ShareCommand, ShareMode,
    },
    sandbox::{
        agent_attachments::{AgentAttachmentService, AttachmentError, AttachmentMetadata},
        store::{AgentStore, SandboxStore, WorkspaceStore, WorktreeStore},
        Agent, AgentOrigin, AgentStatus, AgentWorkState, ConversationState, InMemorySandboxStore,
        Sandbox, SandboxCredentialAuthority, SandboxCredentialState, SandboxLimits, SandboxOrigin,
        SandboxSignInState, SandboxStatus, SandboxWorkState, Workspace, WorkspaceOrigin,
        WorkspaceSource, WorkspaceStatus, WorkspaceWorkState, Worktree, WorktreeStatus,
    },
    AgentId, AgentProfileId, Authorization, Caller, Capability, RuntimeCapabilities,
    RuntimeCapability, SandboxId, SandboxProfileId, SubjectId, WorkspaceId, WorkspaceProfileId,
    WorktreeId,
};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, SystemTime},
};

const AT: &str = "2026-01-01T00:00:00Z";

async fn ready_agent_store() -> (Arc<InMemorySandboxStore>, AgentId) {
    let store = Arc::new(InMemorySandboxStore::default());
    let owner = SubjectId::new("owner");
    let sandbox_id = SandboxId("sbx_attachment".into());
    let workspace_id = WorkspaceId("wks_attachment".into());
    let worktree_id = WorktreeId("wkt_attachment".into());
    let agent_id = AgentId("agt_attachment".into());
    store
        .create_sandbox(Sandbox {
            id: sandbox_id.clone(),
            owner: owner.clone(),
            name: "attachment".into(),
            origin: SandboxOrigin::Manual,
            profile: SandboxProfileSnapshot {
                id: SandboxProfileId("sbp_attachment".into()),
                revision: 1,
                digest: "a".repeat(64),
                always_on: None,
                content: SandboxProfileContent {
                    runtime_image: None,
                    cpu_millis: 1000,
                    memory_mib: 2048,
                    service_scopes: vec![],
                    agent_provider: AgentProvider::default(),
                    model_access: ModelAccess::ChronoaiManaged,
                    max_workspaces: 4,
                    max_agents_per_workspace: 4,
                    workspace_profiles: vec![],
                    software_install_commands: vec![],
                    environment_variables: vec![],
                },
            },
            status: SandboxStatus::Active,
            failure: None,
            runtime: None,
            credential: SandboxCredentialState {
                source: Default::default(),
                service_grants: vec![],
                service_scope: None,
                reaches: vec![],
                key_generation: 1,
                delivered: true,
                current: Some(SandboxCredentialAuthority {
                    generation: 1,
                    provider_key_id: "fixture-key".into(),
                    provider_state_version: 1,
                    issued_at: AT.into(),
                    expires_at: "2026-02-01T00:00:00Z".into(),
                    grant_fingerprint: "a".repeat(64),
                }),
                pending: None,
                revoke_debt: vec![],
                sign_in: SandboxSignInState::NotRequired,
            },
            work: SandboxWorkState::settled(AT.into()),
            limits: SandboxLimits {
                max_workspaces: 4,
                max_agents_per_workspace: 4,
            },
            lifecycle: Default::default(),
            last_activity_at: AT.into(),
            created_at: AT.into(),
            updated_at: AT.into(),
            retired_at: None,
            purge_after: None,
            revision: 1,
        })
        .await
        .unwrap();
    store
        .create_workspace(Workspace {
            id: workspace_id.clone(),
            sandbox_id: sandbox_id.clone(),
            owner: owner.clone(),
            origin: WorkspaceOrigin::Manual,
            profile: WorkspaceProfileSnapshot {
                id: WorkspaceProfileId("wkp_attachment".into()),
                revision: 1,
                digest: "b".repeat(64),
                content: WorkspaceProfileContent {
                    location: WorkspaceLocation::Directory {
                        name: "project".into(),
                    },
                    name: "project".into(),
                    setup_commands: vec![],
                    agent_profiles: vec![],
                },
            },
            name: "project".into(),
            path: "/home/cma/project".into(),
            source: WorkspaceSource::Empty,
            resolved_commit: Some("a".repeat(40)),
            status: WorkspaceStatus::Ready,
            work: WorkspaceWorkState::new(AT.into()),
            next_worktree_number: 1,
            created_at: AT.into(),
            ready_at: Some(AT.into()),
            failed: None,
            removed_at: None,
            revision: 1,
        })
        .await
        .unwrap();
    store
        .create_worktree(Worktree {
            id: worktree_id.clone(),
            workspace_id: workspace_id.clone(),
            sandbox_id: sandbox_id.clone(),
            owner: owner.clone(),
            name: "wt-1".into(),
            path: "/home/cma/project/.worktrees/wt-1".into(),
            branch: "cma/wt-1".into(),
            base_commit: "a".repeat(40),
            status: WorktreeStatus::Ready,
            agent_id: Some(agent_id.clone()),
            revision: 1,
        })
        .await
        .unwrap();
    store
        .create_agent(Agent {
            id: agent_id.clone(),
            worktree_id,
            workspace_id,
            sandbox_id,
            owner,
            creation_key: "attachment-fixture".into(),
            creation_fingerprint: "c".repeat(64),
            profile: AgentProfileSnapshot {
                id: AgentProfileId("agp_attachment".into()),
                revision: 1,
                digest: "d".repeat(64),
                content: AgentProfileContent {
                    isolated_agent: false,
                    model: None,
                    thinking_effort: ThinkingEffort::Medium,
                    permission_level: PermissionLevel::Guarded,
                    skills: vec![],
                    system_prompt: String::new(),
                },
            },
            capabilities: RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            status: AgentStatus::Ready,
            conversation: ConversationState {
                turn_timeout: None,
                preferences: Default::default(),
                managed_guidance_revision: 0,
                observations: Default::default(),
                settings: None,
                conversation_id: Some("fixture-conversation".into()),
                runtime_generation: Some(1),
                last_seq: 0,
                first_message: None,
                active_turn: None,
                operation: None,
                queued_messages: vec![],
            },
            work: AgentWorkState::settled(AT.into()),
            failure: None,
            title: None,
            created_at: AT.into(),
            updated_at: AT.into(),
            ready_at: Some(AT.into()),
            stopped_at: None,
            requested_stop_reason: None,
            stop_reason: None,
            deleted_at: None,
            origin: AgentOrigin::Manual,
            revision: 1,
        })
        .await
        .unwrap();
    (store, agent_id)
}

fn metadata() -> AttachmentMetadata<'static> {
    AttachmentMetadata {
        key: "attachment-upload",
        name: "note.txt",
        media_type: "text/plain",
    }
}

async fn accept_link(
    access: &ResourceAccessService,
    id: &AgentId,
    recipient: &CallerContext,
    mode: ShareMode,
    token: &str,
    key: &str,
) -> ResourceShare {
    let created = access
        .create_agent_share_link(
            &personal_context("owner"),
            None,
            CreateAgentShareLink {
                agent_id: id.clone(),
                audience: AgentShareAudience::Public,
                mode,
                token: token.into(),
                idempotency_key: key.into(),
            },
        )
        .await
        .unwrap();
    access
        .redeem_agent_share_link(recipient, None, &created.share.id, token)
        .await
        .unwrap()
}

async fn assert_forbidden(
    service: &AgentAttachmentService,
    context: &CallerContext,
    credential: Option<&str>,
    id: &AgentId,
) {
    assert!(matches!(
        service
            .admit(&context.caller, Some(context), credential, id, metadata())
            .await,
        Err(AttachmentError::Access(ResourceAccessError::Access(
            AccessError::Forbidden
        )))
    ));
    assert!(matches!(
        service
            .authorize_runtime_upload(context, credential, id)
            .await,
        Err(AttachmentError::Access(ResourceAccessError::Access(
            AccessError::Forbidden
        )))
    ));
}

#[tokio::test]
async fn attachment_requires_selected_write_link_for_the_same_recipient() {
    let (store, id) = ready_agent_store().await;
    let access = Arc::new(ResourceAccessService::new(store, Arc::new(NoOrganizations)));
    let service = AgentAttachmentService::with_writer(access.clone(), Arc::new(NoUpload));
    let mut recipient = personal_context("recipient");
    recipient.caller.authorization =
        Authorization::new([Capability::UseOwnSandboxes, Capability::ControlAnySandbox]);
    let other = personal_context("other");
    let view = accept_link(
        &access,
        &id,
        &recipient,
        ShareMode::View,
        &"a".repeat(64),
        "view-link",
    )
    .await;
    let token = "b".repeat(64);
    let write = accept_link(
        &access,
        &id,
        &other,
        ShareMode::ViewWrite,
        &token,
        "write-link",
    )
    .await;
    let target = ResourceTarget::Agent {
        agent_id: id.clone(),
    };

    // Operator authority can supply OperateAgent, while only the read-only link
    // was selected for this recipient. The other user's write grant must not combine with it.
    let authorized = access
        .authorize(
            &recipient,
            None,
            &target,
            ResourceCapability::OperateAgent,
            AccessPurpose::Mutation {
                started_at: SystemTime::now(),
            },
        )
        .await
        .unwrap();
    assert!(authorized.decision.allows(ResourceCapability::OperateAgent));
    assert!(!authorized
        .decision
        .allows(ResourceCapability::ManageSharing));
    assert_eq!(
        authorized.decision.share_revisions,
        vec![(view.id, view.revision)]
    );
    assert!(authorized.snapshot.shares.contains(&write));
    assert_forbidden(&service, &recipient, None, &id).await;

    // The second recipient of the actual write link is admitted. A contextless
    // caller still has only personal access.
    let write = access
        .redeem_agent_share_link(&recipient, None, &write.id, &token)
        .await
        .unwrap();
    assert_eq!(
        write.link.as_ref().unwrap().accepted_subjects,
        vec![other.caller.subject, recipient.caller.subject.clone()]
    );
    service
        .admit(&recipient.caller, Some(&recipient), None, &id, metadata())
        .await
        .unwrap();
    service
        .authorize_runtime_upload(&recipient, None, &id)
        .await
        .unwrap();
    assert!(matches!(
        service
            .admit(&recipient.caller, None, None, &id, metadata())
            .await,
        Err(AttachmentError::Access(ResourceAccessError::Access(
            AccessError::NotFound
        )))
    ));

    // Remove UseOwnSandboxes. The accepted link is still in the snapshot and
    // names this caller, but the independent operator decision selects no links.
    recipient.caller.authorization = Authorization::new([Capability::ControlAnySandbox]);
    let authorized = access
        .authorize(
            &recipient,
            None,
            &target,
            ResourceCapability::OperateAgent,
            AccessPurpose::Mutation {
                started_at: SystemTime::now(),
            },
        )
        .await
        .unwrap();
    assert!(authorized.snapshot.shares.contains(&write));
    assert!(authorized.decision.share_revisions.is_empty());
    assert!(!authorized
        .decision
        .allows(ResourceCapability::ManageSharing));
    assert_forbidden(&service, &recipient, None, &id).await;

    // A request from the owner's subject still needs ManageSharing authority.
    let mut owner = personal_context("owner");
    service
        .admit(&owner.caller, Some(&owner), None, &id, metadata())
        .await
        .unwrap();
    service
        .authorize_runtime_upload(&owner, None, &id)
        .await
        .unwrap();
    owner.caller.authorization = Authorization::new([Capability::ControlAnySandbox]);
    assert_forbidden(&service, &owner, None, &id).await;
}

#[tokio::test]
async fn attachment_admits_a_selected_write_link_after_unrelated_write_links() {
    let (store, id) = ready_agent_store().await;
    let access = Arc::new(ResourceAccessService::new(store, Arc::new(NoOrganizations)));
    let service = AgentAttachmentService::with_writer(access.clone(), Arc::new(NoUpload));
    let other = personal_context("other");
    let mut recipient = personal_context("recipient");
    recipient.caller.authorization =
        Authorization::new([Capability::UseOwnSandboxes, Capability::ControlAnySandbox]);
    let view = accept_link(
        &access,
        &id,
        &recipient,
        ShareMode::View,
        &"a".repeat(64),
        "view-link",
    )
    .await;
    let mut writes = Vec::new();
    for (digit, key) in [
        ("b", "first-write"),
        ("c", "second-write"),
        ("d", "third-write"),
    ] {
        let token = digit.repeat(64);
        let share = accept_link(&access, &id, &other, ShareMode::ViewWrite, &token, key).await;
        writes.push((share, token));
    }
    writes.sort_by(|(left, _), (right, _)| left.id.cmp(&right.id));

    assert_forbidden(&service, &recipient, None, &id).await;

    // The memory store orders the snapshot by share ID. Redeem the last
    // write link so the two earlier write links remain unrelated.
    let (last_write, token) = writes.last().unwrap();
    let accepted = access
        .redeem_agent_share_link(&recipient, None, &last_write.id, token)
        .await
        .unwrap();
    assert_eq!(accepted.revision, last_write.revision + 1);
    let authorized = access
        .authorize(
            &recipient,
            None,
            &ResourceTarget::Agent {
                agent_id: id.clone(),
            },
            ResourceCapability::OperateAgent,
            AccessPurpose::Mutation {
                started_at: SystemTime::now(),
            },
        )
        .await
        .unwrap();
    assert!(authorized
        .snapshot
        .shares
        .iter()
        .filter(|share| share.mode == ShareMode::ViewWrite)
        .map(|share| &share.id)
        .eq(writes.iter().map(|(share, _)| &share.id)));
    assert!(!authorized
        .decision
        .allows(ResourceCapability::ManageSharing));
    let mut selected = authorized.decision.share_revisions;
    selected.sort();
    let mut expected = [(view.id, view.revision), (accepted.id, accepted.revision)];
    expected.sort();
    assert_eq!(selected.as_slice(), &expected);

    service
        .admit(&recipient.caller, Some(&recipient), None, &id, metadata())
        .await
        .unwrap();
    service
        .authorize_runtime_upload(&recipient, None, &id)
        .await
        .unwrap();
}

#[tokio::test]
async fn attachment_uses_the_write_revision_after_two_selected_view_revisions() {
    let (store, id) = ready_agent_store().await;
    let access = Arc::new(ResourceAccessService::new(store, Arc::new(NoOrganizations)));
    let service = AgentAttachmentService::with_writer(access.clone(), Arc::new(NoUpload));
    let owner = personal_context("owner");
    let mut recipient = personal_context("recipient");
    recipient.caller.authorization =
        Authorization::new([Capability::UseOwnSandboxes, Capability::ControlAnySandbox]);
    let mut shares = Vec::new();
    for (digit, key) in [
        ("a", "first-selected-view-link"),
        ("b", "second-selected-view-link"),
        ("c", "third-selected-view-link"),
    ] {
        shares.push(
            accept_link(
                &access,
                &id,
                &recipient,
                ShareMode::View,
                &digit.repeat(64),
                key,
            )
            .await,
        );
    }
    shares.sort_by(|left, right| left.id.cmp(&right.id));
    assert_forbidden(&service, &recipient, None, &id).await;

    // Keep the same accepted recipient and change only the last selected
    // share to write access. Its new revision must still be considered.
    let last = shares.last().unwrap();
    let write = access
        .change_share(
            &owner,
            None,
            ShareCommand {
                selector: ResourceSelector::Agent {
                    agent_id: id.clone(),
                },
                change: ShareChange::SetMode {
                    share_id: last.id.clone(),
                    mode: ShareMode::ViewWrite,
                },
                expected_share_revision: Some(last.revision),
                idempotency_key: "upgrade-last-view".into(),
            },
        )
        .await
        .unwrap()
        .share;
    assert_eq!(write.revision, last.revision + 1);
    assert_eq!(
        write.link.as_ref().unwrap().accepted_subjects,
        vec![recipient.caller.subject.clone()]
    );
    *shares.last_mut().unwrap() = write;

    let authorized = access
        .authorize(
            &recipient,
            None,
            &ResourceTarget::Agent {
                agent_id: id.clone(),
            },
            ResourceCapability::OperateAgent,
            AccessPurpose::Mutation {
                started_at: SystemTime::now(),
            },
        )
        .await
        .unwrap();
    assert_eq!(authorized.snapshot.shares, shares);
    assert!(!authorized
        .decision
        .allows(ResourceCapability::ManageSharing));
    let expected: Vec<_> = shares
        .iter()
        .map(|share| (share.id.clone(), share.revision))
        .collect();
    assert_eq!(authorized.decision.share_revisions, expected);

    service
        .admit(&recipient.caller, Some(&recipient), None, &id, metadata())
        .await
        .unwrap();
    service
        .authorize_runtime_upload(&recipient, None, &id)
        .await
        .unwrap();
}

#[tokio::test]
async fn attachment_requires_mutation_authority_even_for_the_owner() {
    let (store, id) = ready_agent_store().await;
    let access = Arc::new(ResourceAccessService::new(store, Arc::new(NoOrganizations)));
    let service = AgentAttachmentService::with_writer(access.clone(), Arc::new(NoUpload));
    let mut owner = personal_context("owner");
    owner.credential_source = CredentialSource::RequestBoundRead {
        expires_at: SystemTime::now() + Duration::from_secs(60),
    };
    assert!(owner.validate_principal());
    let target = ResourceTarget::Agent {
        agent_id: id.clone(),
    };
    access
        .authorize(
            &owner,
            None,
            &target,
            ResourceCapability::ViewDetails,
            AccessPurpose::Read,
        )
        .await
        .unwrap();
    assert!(matches!(
        service
            .admit(&owner.caller, Some(&owner), None, &id, metadata())
            .await,
        Err(AttachmentError::Access(ResourceAccessError::Access(
            AccessError::NotFound
        )))
    ));
    assert!(matches!(
        service.authorize_runtime_upload(&owner, None, &id).await,
        Err(AttachmentError::Access(ResourceAccessError::Access(
            AccessError::NotFound
        )))
    ));
}

#[tokio::test]
async fn attachment_admission_is_fenced_by_share_revision_and_downgrade() {
    let (store, id) = ready_agent_store().await;
    let access = Arc::new(ResourceAccessService::new(store, Arc::new(NoOrganizations)));
    let service = AgentAttachmentService::with_writer(access.clone(), Arc::new(NoUpload));
    let recipient = personal_context("recipient");
    let token = "b".repeat(64);
    let write = accept_link(
        &access,
        &id,
        &recipient,
        ShareMode::ViewWrite,
        &token,
        "write-link",
    )
    .await;
    let admission = service
        .admit(&recipient.caller, Some(&recipient), None, &id, metadata())
        .await
        .unwrap();

    // Another redemption changes the selected revision while preserving the
    // first recipient's fresh write authority; its older admission is fenced.
    let new_write = access
        .redeem_agent_share_link(&personal_context("second"), None, &write.id, &token)
        .await
        .unwrap();
    assert_eq!(new_write.revision, write.revision + 1);
    assert!(matches!(
        service.upload(admission, b"note".to_vec()).await,
        Err(AttachmentError::Access(ResourceAccessError::Store(
            ResourceAccessStoreError::Conflict
        )))
    ));
    service
        .authorize_runtime_upload(&recipient, None, &id)
        .await
        .unwrap();
    let fresh = service
        .admit(&recipient.caller, Some(&recipient), None, &id, metadata())
        .await
        .unwrap();

    let downgraded = access
        .change_share(
            &personal_context("owner"),
            None,
            ShareCommand {
                selector: ResourceSelector::Agent {
                    agent_id: id.clone(),
                },
                change: ShareChange::SetMode {
                    share_id: new_write.id,
                    mode: ShareMode::View,
                },
                expected_share_revision: Some(new_write.revision),
                idempotency_key: "downgrade-link".into(),
            },
        )
        .await
        .unwrap()
        .share;
    assert_eq!(downgraded.revision, new_write.revision + 1);
    assert!(matches!(
        service.upload(fresh, b"note".to_vec()).await,
        Err(AttachmentError::Access(ResourceAccessError::Store(
            ResourceAccessStoreError::Conflict
        )))
    ));
    assert_forbidden(&service, &recipient, None, &id).await;
}

struct AdminOrganization;

#[async_trait::async_trait]
impl OrganizationAuthority for AdminOrganization {
    async fn organization_context(
        &self,
        caller: &Caller,
        credential: &str,
        organization: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        assert_eq!(credential, "fixture-credential");
        assert_eq!(organization.as_str(), "org");
        let mut context = personal_context(caller.subject.as_str());
        context.caller = caller.clone();
        let now = SystemTime::now();
        context.memberships.push(OrganizationMembership::new(
            context.credential.clone(),
            organization.clone(),
            OrganizationRole::Admin,
            now,
            now + layer2_core::resource_access::MAX_MEMBERSHIP_AGE,
        )?);
        Ok(context)
    }

    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        panic!("unexpected organization choices")
    }
}

#[tokio::test]
async fn legacy_organization_grants_do_not_authorize_attachment_writes() {
    let (store, id) = ready_agent_store().await;
    let access = Arc::new(ResourceAccessService::new(
        store,
        Arc::new(AdminOrganization),
    ));
    let service = AgentAttachmentService::with_writer(access.clone(), Arc::new(NoUpload));
    let owner = personal_context("owner");
    let recipient = personal_context("recipient");
    let credential = Some("fixture-credential");
    let selectors = [
        ResourceSelector::Sandbox {
            sandbox_id: SandboxId("sbx_attachment".into()),
        },
        ResourceSelector::Agent {
            agent_id: id.clone(),
        },
    ];
    let mut expected_grants = Vec::new();
    // The whole-Sandbox grant supplies the isolation prerequisite for the
    // legacy narrow interactive grant. Neither grant contains a link.
    for (selector, key) in selectors.into_iter().zip(["whole-org", "narrow-org"]) {
        let share = access
            .change_share(
                &owner,
                credential,
                ShareCommand {
                    selector,
                    change: ShareChange::Create {
                        target_org_id: SubjectId::new("org"),
                        mode: ShareMode::OrgRoles,
                    },
                    expected_share_revision: None,
                    idempotency_key: key.into(),
                },
            )
            .await
            .unwrap()
            .share;
        assert!(share.link.is_none());
        expected_grants.push((share.id, share.revision));
    }
    let target = ResourceTarget::Agent {
        agent_id: id.clone(),
    };
    let authorized = access
        .authorize(
            &recipient,
            credential,
            &target,
            ResourceCapability::OperateAgent,
            AccessPurpose::Mutation {
                started_at: SystemTime::now(),
            },
        )
        .await
        .unwrap();
    assert!(authorized.decision.allows(ResourceCapability::OperateAgent));
    assert!(!authorized
        .decision
        .allows(ResourceCapability::ManageSharing));
    let mut actual_grants = authorized.decision.share_revisions;
    actual_grants.sort();
    expected_grants.sort();
    assert_eq!(actual_grants, expected_grants);
    assert_forbidden(&service, &recipient, credential, &id).await;
}

struct DeletingOnRecheck(AtomicUsize);

#[async_trait::async_trait]
impl AccountStanding for DeletingOnRecheck {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        assert_eq!(subject.as_str(), "owner");
        Ok(self.0.fetch_add(1, Ordering::SeqCst) != 0)
    }
}

#[tokio::test]
async fn runtime_attachment_authority_rechecks_account_after_admission() {
    let (store, id) = ready_agent_store().await;
    let standing = Arc::new(DeletingOnRecheck(AtomicUsize::new(0)));
    let access = ResourceAccessService::new(store, Arc::new(NoOrganizations))
        .with_account_standing(standing.clone());
    let service = AgentAttachmentService::with_writer(Arc::new(access), Arc::new(NoUpload));
    assert!(matches!(
        service
            .authorize_runtime_upload(&personal_context("owner"), None, &id)
            .await,
        Err(AttachmentError::Access(
            ResourceAccessError::AccountDeletionInProgress
        ))
    ));
    assert_eq!(standing.0.load(Ordering::SeqCst), 2);
}

#[path = "attachment_projection.rs"]
mod projection;

#[path = "attachment_unavailability.rs"]
mod unavailability;
