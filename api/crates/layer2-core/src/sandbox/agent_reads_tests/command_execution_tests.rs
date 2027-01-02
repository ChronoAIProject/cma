use crate::sandbox::agent_io::AgentCommandPolicy as _;
use super::*;
use crate::ids::{AgentCommandId, AgentResponseId};
use crate::sandbox::store::SandboxMutationGuard;
use layer3_adapter::{ConversationInput, ConversationInputSender};

#[path = "command_revival_tests.rs"]
mod revival;

#[path = "command_audit_tests.rs"]
mod audit;

#[path = "command_lifecycle_dispatch_tests.rs"]
mod lifecycle_dispatch;

#[path = "composer_admission_tests.rs"]
mod composer_admission;

#[path = "command_funding_tests.rs"]
pub(super) mod funding;

pub(super) async fn grant(store: &InMemorySandboxStore, mode: ShareMode) -> ResourceShare {
    let snapshot = store
        .resource_access_snapshot(&ResourceTarget::Sandbox {
            sandbox_id: SandboxId("sandbox".into()),
        })
        .await
        .unwrap();
    store
        .mutate_share(ShareMutation {
            selector: ResourceSelector::Sandbox {
                sandbox_id: SandboxId("sandbox".into()),
            },
            owner: snapshot
                .scope(&ResourceTarget::Sandbox {
                    sandbox_id: SandboxId("sandbox".into()),
                })
                .unwrap()
                .owner,
            actor: context("owner").actor,
            key_sha256: command_key_digest("execution-share").unwrap(),
            change: ShareChange::Create {
                target_org_id: SubjectId::new("org"),
                mode,
            },
            expected_share_revision: None,
            policy_fence: snapshot.fence(),
            proposed_id: "execution-share".into(),
            at: crate::now_rfc3339(),
        })
        .await
        .unwrap()
        .share
}

async fn claim(store: &InMemorySandboxStore, agent: &Agent, actor: &str) -> AdmittedAgentCommand {
    queue(store, agent, actor, "execution").await;
    let now = SystemTime::now();
    store
        .claim_next_command(CommandClaimRequest {
            agent_id: agent.id.clone(),
            holder: "worker".into(),
            now: crate::rfc3339_at(now),
            expires_at: crate::rfc3339_at(now + Duration::from_secs(30)),
        })
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn busy_lane_does_not_reauthorize_revival_of_an_active_parent() {
    use crate::sandbox::agent_io::*;
    struct Checked(CommandExecutionAuthorization, AtomicUsize);
    #[async_trait]
    impl AgentCommandExecution for Checked {
        async fn check_queued(&self, _: &AdmittedAgentCommand) -> CommandReadiness {
            unreachable!()
        }
        async fn check_queued_with_authority(
            &self,
            _: &AdmittedAgentCommand,
        ) -> (CommandReadiness, Option<QueuedCommandAuthorization>) {
            (
                CommandReadiness::Ready,
                Some(QueuedCommandAuthorization::Execute(self.0.clone())),
            )
        }
        async fn prepare_queued(
            &self,
            _: &AdmittedAgentCommand,
        ) -> Result<(), CommandPreparationError> {
            self.1.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        async fn execute(&self, _: &AdmittedAgentCommand) -> CommandAttempt {
            panic!("the first command owns the lane")
        }
    }
    let (store, access, _, agent) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
    let held = claim(&store, &agent, "owner").await;
    let waiting = queue(&store, &agent, "owner", "queued").await;
    let authority = access
        .authorize_personal_command_execution(&context("owner").caller, &waiting.receipt.envelope)
        .await
        .unwrap();
    let checked = Arc::new(Checked(authority, AtomicUsize::new(0)));
    let worker = AgentCommandWorker::new(store.clone(), checked.clone(), "peer".into()).unwrap();
    let delay = worker
        .run_scheduled(&waiting.receipt.envelope.command_id)
        .await
        .unwrap();
    assert!(!delay.is_zero());
    assert_eq!(checked.1.load(Ordering::SeqCst), 0);
    tokio::time::advance(MAX_MEMBERSHIP_AGE + Duration::from_secs(1)).await;
    worker
        .run_scheduled(&waiting.receipt.envelope.command_id)
        .await
        .unwrap();
    assert_eq!(checked.1.load(Ordering::SeqCst), 1);
    for command in [held, waiting] {
        assert_eq!(
            store
                .get_command(&command.receipt.envelope.command_id)
                .await
                .unwrap(),
            Some(command)
        );
    }
}

struct Runtime {
    store: Arc<InMemorySandboxStore>,
    sender: ConversationInputSender,
    revoke: Mutex<Option<ResourceShare>>,
    at: usize,
    resolutions: AtomicUsize,
}

#[async_trait]
impl AgentRuntimeRegistry for Runtime {
    async fn resolve(
        &self,
        _: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        if self.resolutions.fetch_add(1, Ordering::SeqCst) + 1 == self.at {
            let grant = self.revoke.lock().unwrap().take();
            if let Some(grant) = grant {
                share(&self.store, Some(grant)).await;
            }
        }
        Ok(AgentRuntimeConnection {
            capabilities: RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            input: self.sender.clone(),
        })
    }
    async fn fence(&self, _: &AgentId, _: u64) -> Result<(), AgentRuntimeError> {
        Ok(())
    }
}

fn runtime(
    store: Arc<InMemorySandboxStore>,
    revoke: Option<ResourceShare>,
    at: usize,
) -> (Arc<Runtime>, Arc<AtomicUsize>) {
    let sends = Arc::new(AtomicUsize::new(0));
    let sent = sends.clone();
    let sender = ConversationInputSender::spawn(4, move |_| {
        sent.fetch_add(1, Ordering::SeqCst);
        async { Ok(()) }
    });
    (
        Arc::new(Runtime {
            store,
            sender,
            revoke: Mutex::new(revoke),
            at,
            resolutions: AtomicUsize::new(0),
        }),
        sends,
    )
}

#[tokio::test]
async fn shared_admin_executes_once_with_actual_actor_and_retained_owner() {
    let (store, access, _, agent) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
    grant(&store, ShareMode::OrgRoles).await;
    let command = claim(&store, &agent, "admin").await;
    let authorization = access
        .authorize_command_execution(
            &context("admin"),
            "selected-credential",
            &command.receipt.envelope,
        )
        .await
        .unwrap();
    assert_eq!(authorization.caller().subject, SubjectId::new("admin"));
    let (observed, parent) = authorization
        .readiness_target(&command.receipt.envelope)
        .expect("ordinary input already read its target at authorization");
    assert_eq!(observed, &agent);
    assert_eq!(parent.id, agent.sandbox_id);
    assert!(authorization
        .interrupt_readiness_target(&command.receipt.envelope)
        .is_none());
    let (runtime, sends) = runtime(store.clone(), None, 0);
    let operations = AgentOperationService::new(store.clone(), runtime);
    operations
        .execute_resource_claim(&authorization, &command)
        .await
        .unwrap();
    let retained = store
        .get_command(&command.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.receipt, command.receipt);
    assert!(retained.work.dispatch.is_some());
    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(current.owner, agent.owner);
    assert_eq!(current.profile, agent.profile);
    assert_eq!(
        current.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert!(operations
        .execute_resource_claim(&authorization, &command)
        .await
        .is_err());
    assert_eq!(sends.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn view_grant_members_and_actor_substitution_cannot_obtain_execution_proof() {
    for mode in [ShareMode::View, ShareMode::OrgRoles] {
        let (store, access, authority, agent) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
        grant(&store, mode).await;
        let command = claim(&store, &agent, "admin").await;
        for role in [
            OrganizationRole::Viewer,
            OrganizationRole::Member,
            OrganizationRole::Admin,
        ] {
            *authority.membership.lock().unwrap() = Ok(role);
            let result = access
                .authorize_command_execution(
                    &context("admin"),
                    "selected-credential",
                    &command.receipt.envelope,
                )
                .await;
            assert_eq!(
                result.is_ok(),
                mode == ShareMode::OrgRoles && role == OrganizationRole::Admin
            );
        }
        assert!(access
            .authorize_command_execution(
                &context("owner"),
                "selected-credential",
                &command.receipt.envelope
            )
            .await
            .is_err());
        assert!(access
            .authorize_personal_command_execution(
                &context("admin").caller,
                &command.receipt.envelope
            )
            .await
            .is_err());
        let mut channel = command.receipt.envelope.clone();
        channel.source.kind = AgentSourceKind::Channel;
        assert!(access
            .authorize_command_execution(&context("admin"), "selected-credential", &channel)
            .await
            .is_err());
        assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
    }
}

#[tokio::test]
async fn revocation_during_runtime_lookup_fences_binding_and_final_writer() {
    for at in [1, 2] {
        let (store, access, _, agent) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
        let grant = grant(&store, ShareMode::OrgRoles).await;
        let command = claim(&store, &agent, "admin").await;
        let authorization = access
            .authorize_command_execution(
                &context("admin"),
                "selected-credential",
                &command.receipt.envelope,
            )
            .await
            .unwrap();
        let (runtime, sends) = runtime(store.clone(), Some(grant), at);
        let operations = AgentOperationService::new(store.clone(), runtime.clone());
        let result = operations
            .execute_resource_claim(&authorization, &command)
            .await;
        assert!(result.is_err());
        assert_eq!(sends.load(Ordering::SeqCst), 0);
        let retained = store
            .get_command(&command.receipt.envelope.command_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(retained.receipt, command.receipt);
        assert_eq!(retained.work.dispatch.is_some(), at == 2);
        if at == 2 {
            let current = store.get_agent(&agent.id).await.unwrap().unwrap();
            assert_eq!(
                current.conversation.operation.unwrap().state,
                AgentOperationDelivery::PreWriteFailed,
                "{result:?}"
            );
            assert_eq!(current.status, AgentStatus::Ready);
        } else {
            assert_eq!(
                store.get_agent(&agent.id).await.unwrap(),
                Some(agent.clone())
            );
        }
        assert!(access
            .authorize_personal(
                &context("owner").caller,
                &ResourceTarget::Agent { agent_id: agent.id },
                ResourceCapability::Interact
            )
            .await
            .is_ok());
        runtime
            .sender
            .send(ConversationInput::Cancel)
            .await
            .unwrap();
        assert_eq!(sends.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn held_proof_expires_without_renewal_and_cannot_adopt_changed_command() {
    let (store, access, _, agent) = execution_fixture(Duration::from_millis(100)).await;
    grant(&store, ShareMode::OrgRoles).await;
    let command = claim(&store, &agent, "admin").await;
    let authorization = access
        .authorize_command_execution(
            &context("admin"),
            "selected-credential",
            &command.receipt.envelope,
        )
        .await
        .unwrap();
    let mut changed = command.receipt.envelope.clone();
    changed.command = AgentCommand::message("different effect");
    changed.request_fingerprint = changed.command.fingerprint().unwrap();
    assert!(authorization.fence().require_envelope(&changed).is_err());
    assert!(authorization.readiness_target(&changed).is_none());
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(authorization
        .readiness_target(&command.receipt.envelope)
        .is_none());
    assert!(authorization.current_snapshot().await.is_err());
    let (runtime, sends) = runtime(store.clone(), None, 0);
    assert!(AgentOperationService::new(store.clone(), runtime)
        .execute_resource_claim(&authorization, &command)
        .await
        .is_err());
    assert_eq!(sends.load(Ordering::SeqCst), 0);
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
}

#[tokio::test(start_paused = true)]
async fn execution_fence_rejects_changed_ancestry_and_regressing_revisions() {
    let (store, access, _, agent) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
    let mut workspace = store.get_workspace(&agent.workspace_id).await.unwrap().unwrap();
    let revision = workspace.revision;
    workspace.revision += 1;
    store.save_workspace(revision, workspace).await.unwrap();
    let mut worktree = store.get_worktree(&agent.worktree_id).await.unwrap().unwrap();
    let revision = worktree.revision;
    worktree.revision += 1;
    store.save_worktree(revision, worktree).await.unwrap();
    grant(&store, ShareMode::OrgRoles).await;
    let command = claim(&store, &agent, "admin").await;
    let authority = access
        .authorize_command_execution(
            &context("admin"),
            "selected-credential",
            &command.receipt.envelope,
        )
        .await
        .unwrap();
    authority.require_source_guard().unwrap();
    let snapshot = authority.current_snapshot().await.unwrap();
    let fence = authority.fence();
    fence.require_current().unwrap();
    fence.validate_snapshot(&snapshot).unwrap();

    let mut advanced = snapshot.clone();
    advanced.lineage.agent.as_mut().unwrap().revision += 1;
    advanced.lineage.workspace.as_mut().unwrap().revision += 1;
    advanced.lineage.worktree.as_mut().unwrap().revision += 1;
    fence.validate_snapshot(&advanced).unwrap();

    let expect_conflict = |changed: &ResourceAccessSnapshot| {
        changed.scope(&fence.target()).unwrap();
        assert!(matches!(
            fence.validate_snapshot(changed),
            Err(ResourceAccessError::Store(ResourceAccessStoreError::Conflict))
        ));
    };
    let mut changed = snapshot.clone();
    changed.lineage.worktree.as_mut().unwrap().base_commit.push('x');
    expect_conflict(&changed);
    let mut changed = snapshot.clone();
    changed
        .lineage
        .agent
        .as_mut()
        .unwrap()
        .profile
        .content
        .system_prompt
        .push('x');
    expect_conflict(&changed);
    let mut changed = snapshot.clone();
    changed.lineage.agent.as_mut().unwrap().profile.content.model = Some("changed".into());
    expect_conflict(&changed);
    let mut changed = snapshot.clone();
    changed.lineage.agent.as_mut().unwrap().profile.content.skills.push(crate::profiles::SkillRef {
        source: crate::profiles::SkillSource::Ornn,
        id: crate::ids::SkillId("skill_fixture".into()),
        version: Some("1".into()),
    });
    expect_conflict(&changed);
    let mut original = snapshot.lineage.clone();
    let skills = &mut original.agent.as_mut().unwrap().profile.content.skills;
    skills.clear();
    skills.push(crate::profiles::SkillRef {
        source: crate::profiles::SkillSource::Ornn,
        id: crate::ids::SkillId("first".into()),
        version: Some("1".into()),
    });
    skills.push(crate::profiles::SkillRef {
        source: crate::profiles::SkillSource::Ornn,
        id: crate::ids::SkillId("second".into()),
        version: None,
    });
    use crate::sandbox::agent_io::execution_authority::same_ancestry;
    assert!(same_ancestry(&original, &original.clone()));
    let mut reordered = original.clone();
    reordered.agent.as_mut().unwrap().profile.content.skills.swap(0, 1);
    assert!(!same_ancestry(&original, &reordered));
    let mut version = original.clone();
    version.agent.as_mut().unwrap().profile.content.skills[0].version = Some("2".into());
    assert!(!same_ancestry(&original, &version));

    let mut changed = snapshot.clone();
    changed.lineage.workspace.as_mut().unwrap().created_at = "2025-01-01T00:00:00Z".into();
    expect_conflict(&changed);
    let mut changed = snapshot.clone();
    changed.lineage.worktree.as_mut().unwrap().revision -= 1;
    expect_conflict(&changed);
    let mut changed = snapshot.clone();
    changed.lineage.agent.as_mut().unwrap().revision -= 1;
    expect_conflict(&changed);
    let mut changed = snapshot.clone();
    changed.lineage.workspace.as_mut().unwrap().revision -= 1;
    expect_conflict(&changed);
}

struct OwnerConnections(Arc<Mutex<Vec<SubjectId>>>);
#[async_trait]
impl SandboxCredentialPrerequisite for OwnerConnections {
    async fn check(&self, owner: &SubjectId) -> Result<(), SandboxCredentialPrerequisiteError> {
        self.0.lock().unwrap().push(owner.clone());
        Ok(())
    }
}

#[tokio::test]
async fn organization_owned_execution_keeps_runtime_credentials_with_resource_owner() {
    let (store, access, authority, agent) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    store.set_resource_policy_for_test(ResourcePolicyRecord {
        sandbox_id: parent.id.clone(),
        sandbox_created_at: parent.created_at.clone(),
        owner: ResourceOwner::Organization {
            subject: parent.owner.clone(),
        },
        revision: 1,
        organization_evidence: Some(OrganizationOwnershipEvidence {
            issuer: "https://identity.test".into(),
            organization: parent.owner.clone(),
            admitted_by: context("admin").actor,
            verified_at: crate::now_rfc3339(),
        }),
    });
    let command = claim(&store, &agent, "admin").await;
    *authority.membership.lock().unwrap() = Ok(OrganizationRole::Member);
    assert!(access
        .authorize_command_execution(
            &context("admin"),
            "selected-credential",
            &command.receipt.envelope
        )
        .await
        .is_err());
    *authority.membership.lock().unwrap() = Ok(OrganizationRole::Admin);
    let proof = access
        .authorize_command_execution(
            &context("admin"),
            "selected-credential",
            &command.receipt.envelope,
        )
        .await
        .unwrap();
    let checked_owners = Arc::new(Mutex::new(Vec::new()));
    let (runtime, sends) = runtime(store.clone(), None, 0);
    AgentOperationService::new(store.clone(), runtime)
        .with_connections(Arc::new(OwnerConnections(checked_owners.clone())))
        .execute_resource_claim(&proof, &command)
        .await
        .unwrap();
    assert_eq!(*checked_owners.lock().unwrap(), vec![parent.owner.clone()]);
    let retained = store
        .get_command(&command.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        retained.receipt.envelope.owner,
        ResourceOwner::Organization {
            subject: parent.owner
        }
    );
    assert_eq!(retained.receipt.envelope.actor, context("admin").actor);
    assert_eq!(sends.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn execution_grant_requires_the_original_owner_and_message_or_interrupt() {
    use crate::guild_shares::{
        launch::{GuildLaunchGrant, Instant}, GuildShare, GuildShareId, GuildShareState,
    };
    use crate::sandbox::agent_io::{AgentActor, AgentSourceKind};

    let (store, access, _, agent) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
    let command = claim(&store, &agent, "owner").await;
    let share = GuildShare {
        share_id: GuildShareId::generate(),
        owner: agent.owner.clone(),
        guild_workspace_id: "gws_alpha".into(),
        current_agent_id: agent.id.clone(),
        agent_lineage: vec![agent.id.clone()],
        state: GuildShareState::Active,
        mapping_version: 1,
        created_at: "2026-12-23T10:00:00Z".into(),
        updated_at: "2026-12-23T10:00:00Z".into(),
    };
    let now = Instant::parse(share.created_at.clone()).unwrap();
    let grant = GuildLaunchGrant::new(&share, "a".repeat(64), &now, "2026-12-30T10:00:00Z").unwrap();
    let mut envelope = command.receipt.envelope.clone();
    envelope.authorization = grant.command_authority();
    envelope.source.kind = AgentSourceKind::Api;
    envelope.actor = AgentActor::Api { subject: agent.owner.clone(), delegation_id: None };
    envelope.command = AgentCommand::message("send");
    envelope.request_fingerprint = envelope.command.fingerprint().unwrap();
    assert!(grant.admits(&envelope));
    access.authorize_guild_grant_execution(&grant, &envelope).await.unwrap();

    let mut foreign = envelope.clone();
    foreign.actor = AgentActor::Api { subject: SubjectId::new("foreign"), delegation_id: None };
    assert!(matches!(
        access.authorize_guild_grant_execution(&grant, &foreign).await,
        Err(ResourceAccessError::Access(AccessError::NotFound))
    ));
    let mut malformed = envelope.clone();
    malformed.request_fingerprint.push('x');
    assert!(matches!(
        access.authorize_guild_grant_execution(&grant, &malformed).await,
        Err(ResourceAccessError::Access(AccessError::NotFound))
    ));
    envelope.command = AgentCommand::Interrupt;
    envelope.request_fingerprint = envelope.command.fingerprint().unwrap();
    assert!(grant.interrupts(&envelope));
    access.authorize_guild_grant_execution(&grant, &envelope).await.unwrap();
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
}

#[tokio::test]
async fn a_grant_reaches_only_its_owners_own_agent_and_only_to_send_stop_or_wake() {
    let (_, access, _, owned_agent) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
    let owner = &owned_agent.owner;
    let agent = ResourceTarget::Agent {
        agent_id: owned_agent.id.clone(),
    };
    let sandbox = ResourceTarget::Sandbox {
        sandbox_id: owned_agent.sandbox_id.clone(),
    };
    let authorize = |subject: &SubjectId, target: &ResourceTarget, capability| {
        let (access, subject, target) = (access.clone(), subject.clone(), target.clone());
        async move {
            access
                .authorize_guild_launch(&subject, &target, capability)
                .await
        }
    };
    let send = authorize(owner, &agent, ResourceCapability::Interact)
        .await
        .unwrap();
    assert_eq!(
        send.decision.capabilities().collect::<Vec<_>>(),
        vec![ResourceCapability::Interact]
    );
    assert!(send.decision.is_guild_launch());
    let wake = authorize(owner, &sandbox, ResourceCapability::ManageSandbox)
        .await
        .unwrap();
    assert_eq!(
        wake.decision.capabilities().collect::<Vec<_>>(),
        vec![ResourceCapability::ManageSandbox]
    );
    // Interrupting is the one further thing, and the command store admits
    // it only against a turn the same grant began.
    let stop = authorize(owner, &agent, ResourceCapability::OperateAgent)
        .await
        .unwrap();
    assert_eq!(
        stop.decision.capabilities().collect::<Vec<_>>(),
        vec![ResourceCapability::OperateAgent]
    );
    assert!(stop.decision.is_guild_launch());
    for (subject, target, capability) in [
        (owner, &agent, ResourceCapability::ResolveApproval),
        (owner, &agent, ResourceCapability::ViewHistory),
        (owner, &agent, ResourceCapability::ManageSharing),
        (owner, &agent, ResourceCapability::ManageSandbox),
        (owner, &sandbox, ResourceCapability::Interact),
        (owner, &sandbox, ResourceCapability::OperateAgent),
        (
            &SubjectId::new("other"),
            &agent,
            ResourceCapability::Interact,
        ),
    ] {
        assert!(matches!(
            authorize(subject, target, capability).await,
            Err(ResourceAccessError::Access(AccessError::NotFound))
        ));
    }
}

#[tokio::test]
async fn t3_held_input_refuses_changed_grants_for_the_same_actor() {
    let (store, access, _, agent) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
    grant(&store, ShareMode::OrgRoles).await;
    let command = claim(&store, &agent, "admin").await;
    let authority = access
        .authorize_command_execution(
            &context("admin"),
            "selected-credential",
            &command.receipt.envelope,
        )
        .await
        .unwrap();
    let mut changed = authority.caller().clone();
    changed.authorization = crate::Authorization::new(
        authority.caller().authorization.iter().chain([crate::Capability::ReadEventLog]),
    );
    assert_eq!(changed.subject, authority.caller().subject);
    assert_ne!(changed.authorization, authority.caller().authorization);
    assert!(changed.authorization.allows(crate::Capability::UseOwnSandboxes));
    let (runtime, sends) = runtime(store.clone(), None, 0);
    let mut service = AgentOperationService::new(store.clone(), runtime).as_ref().clone();
    service.command_claim = Some(command.work.lease.as_ref().unwrap().claim.clone());
    service.execution_authority = Some(authority.clone());

    let result = service.execute_command(&changed, &agent.id, AgentCommand::message("input")).await;
    assert_eq!(result.unwrap_err(), AgentOperationError::Forbidden);
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent.clone()));
    assert_eq!(sends.load(Ordering::SeqCst), 0);

    let (observed, parent) = service.owned_agent(authority.caller(), &agent.id).await.unwrap();
    assert_eq!(observed, agent);
    assert_eq!(parent.unwrap().id, observed.sandbox_id);
}

#[tokio::test(start_paused = true)]
async fn t3_settings_authority_precedes_execution_and_preserves_snapshot_conflict() {
    let (store, access, _, agent) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
    let shared = grant(&store, ShareMode::OrgRoles).await;
    let command = claim(&store, &agent, "admin").await;
    let execution = access
        .authorize_command_execution(
            &context("admin"),
            "selected-credential",
            &command.receipt.envelope,
        )
        .await
        .unwrap();
    let owner = context("owner");
    let settings = access
        .authorize_agent_settings(
            &owner,
            Some("selected-credential"),
            &agent.id,
            &agent.settings(),
        )
        .await
        .unwrap();
    let (runtime, sends) = runtime(store.clone(), None, 0);
    let mut service = AgentOperationService::new(store.clone(), runtime).as_ref().clone();
    service.settings_authority = Some(settings);
    service.execution_authority = Some(execution);

    let (observed, parent) = service.owned_agent(&owner.caller, &agent.id).await.unwrap();
    assert_eq!(observed, agent);
    assert_eq!(parent.unwrap().id, observed.sandbox_id);

    share(&store, Some(shared)).await;
    assert!(service.require_owner_authority(&owner.caller).is_ok());
    assert_eq!(
        service.owned_agent(&owner.caller, &agent.id).await.unwrap_err(),
        AgentOperationError::Conflict,
    );
    assert_eq!(sends.load(Ordering::SeqCst), 0);
}
