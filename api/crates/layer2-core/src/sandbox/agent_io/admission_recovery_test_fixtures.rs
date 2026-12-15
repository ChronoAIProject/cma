use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, SystemTime};

use async_trait::async_trait;

use super::super::*;
use crate::resource_access::*;
use crate::sandbox::store::{AgentStore, InMemorySandboxStore, PageRequest};
use crate::sandbox::{AgentListQuery, AgentStatus, AgentStopReason, OwnerSandboxQuery};
use crate::{Authorization, Caller, Capability, SandboxId, SubjectId};

#[path = "admission_recovery_test_seed.rs"]
mod seed;

pub(super) struct Harness {
    pub(super) store: Arc<InMemorySandboxStore>,
    pub(super) command_store: Arc<RecoveryStore>,
    pub(super) authority: Arc<RecoveryAuthority>,
    pub(super) service: Arc<AgentCommandService>,
}

impl Harness {
    pub(super) async fn new(authority_id: &str, replay_principal: Option<&str>) -> Self {
        let store = seed::ready_store().await;
        let command_store = RecoveryStore::new(store.clone());
        let authority = RecoveryAuthority::new(default_authority(authority_id, replay_principal));
        let access = Arc::new(ResourceAccessService::new(
            command_store.clone(),
            authority.clone(),
        ));
        let service = AgentCommandService::new(command_store.clone(), access, authority.clone());
        Self {
            store,
            command_store,
            authority,
            service,
        }
    }

    pub(super) async fn admit_and_reject_terminal(
        &self,
        caller: &CallerContext,
        source: CommandSubmissionSource,
        key: &str,
    ) -> CommandStatusView {
        let accepted = self
            .service
            .admit(caller, "selected-credential", source, submission(key))
            .await
            .unwrap();
        let record = self
            .store
            .get_command(&accepted.receipt.command_id)
            .await
            .unwrap()
            .unwrap();
        self.store
            .reject_unclaimed_command(
                &accepted.receipt.command_id,
                record.revision,
                CommandFailureCode::AuthorityRevoked,
                crate::now_rfc3339(),
            )
            .await
            .unwrap();
        let updated = self
            .store
            .get_command(&accepted.receipt.command_id)
            .await
            .unwrap()
            .unwrap();
        CommandStatusView::from_record(&updated)
    }

    pub(super) fn reset_counters(&self) {
        self.authority.calls.store(0, Ordering::SeqCst);
        self.command_store.read_calls.store(0, Ordering::SeqCst);
    }
}

pub(super) fn caller_context(subject: &str, expires_at: Option<SystemTime>) -> CallerContext {
    CallerContext {
        credential_source: match expires_at {
            Some(expires_at) => CredentialSource::Independent {
                expires_at: Some(expires_at),
            },
            None => CredentialSource::Retained,
        },
        caller: Caller::new(
            SubjectId::new(subject),
            Authorization::new([Capability::UseOwnSandboxes]),
        ),
        credential: CredentialContext {
            issuer: "https://identity.test".into(),
            subject: SubjectId::new(subject),
            credential_id: format!("cred-{subject}"),
        },
        actor: ResourceActor::Api {
            subject: SubjectId::new(subject),
            delegation_id: None,
        },
        memberships: Vec::new(),
    }
}

pub(super) fn submission(key: &str) -> CommandSubmission {
    CommandSubmission {
        agent_id: AgentId("agent".into()),
        command: AgentCommand::message("private input"),
        idempotency_key: key.into(),
        expected_agent_revision: None,
        requested_model: None,
    }
}

pub(super) fn default_authority(
    id: &str,
    replay_principal: Option<&str>,
) -> AgentAuthorizationRevision {
    AgentAuthorizationRevision {
        authority_id: id.into(),
        policy_revision: 1,
        grant_revision: None,
        replay_principal: replay_principal.map(str::to_owned),
    }
}

pub(super) async fn mutate_share(
    store: &InMemorySandboxStore,
    key: &str,
    mode: ShareMode,
    revoke: Option<ResourceShare>,
) -> ResourceShare {
    let target = ResourceTarget::Sandbox {
        sandbox_id: SandboxId("sandbox".into()),
    };
    let snapshot = store.resource_access_snapshot(&target).await.unwrap();
    let change = revoke.as_ref().map_or(
        ShareChange::Create {
            target_org_id: SubjectId::new("org"),
            mode,
        },
        |share| ShareChange::Revoke {
            share_id: share.id.clone(),
        },
    );
    store
        .mutate_share(ShareMutation {
            selector: ResourceSelector::Sandbox {
                sandbox_id: SandboxId("sandbox".into()),
            },
            owner: ResourceOwner::Person {
                subject: SubjectId::new("owner"),
            },
            actor: ResourceActor::Human {
                subject: SubjectId::new("owner"),
            },
            key_sha256: command_key_digest(key).unwrap(),
            change,
            expected_share_revision: revoke.as_ref().map(|share| share.revision),
            policy_fence: snapshot.fence(),
            proposed_id: format!("share-{key}"),
            at: crate::now_rfc3339(),
        })
        .await
        .unwrap()
        .share
}

#[derive(Clone)]
pub(super) enum RefreshMutation {
    None,
    StopAgent,
    ActiveTurnChange,
    PolicyDrift,
    RevokeShare(Box<ResourceShare>),
    Sleep(Duration),
}

#[derive(Clone)]
enum SnapshotMutation {
    PolicyDrift,
    RevokeShare(Box<ResourceShare>),
}

#[derive(Clone)]
pub(super) enum ReadHook {
    MutatePolicy,
    Sleep(Duration),
}

pub(super) struct RecoveryStore {
    inner: Arc<InMemorySandboxStore>,
    known_aborted_on_next: Mutex<Option<RefreshMutation>>,
    snapshot_hook: Mutex<Option<(usize, SnapshotMutation)>>,
    read_admitted_hook: Mutex<Option<ReadHook>>,
    pub(super) read_calls: AtomicUsize,
    pub(super) reserve_calls: AtomicUsize,
}

impl RecoveryStore {
    fn new(inner: Arc<InMemorySandboxStore>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            known_aborted_on_next: Mutex::new(None),
            snapshot_hook: Mutex::new(None),
            read_admitted_hook: Mutex::new(None),
            read_calls: AtomicUsize::new(0),
            reserve_calls: AtomicUsize::new(0),
        })
    }

    pub(super) fn arm_known_aborted(&self, mutation: RefreshMutation) {
        *self.known_aborted_on_next.lock().unwrap() = Some(mutation);
    }

    pub(super) fn arm_read_hook(&self, hook: ReadHook) {
        *self.read_admitted_hook.lock().unwrap() = Some(hook);
    }
}

pub(super) struct RecoveryAuthority {
    first: Mutex<Result<AgentAuthorizationRevision, CommandAuthorizationError>>,
    refresh: Mutex<Option<Result<AgentAuthorizationRevision, CommandAuthorizationError>>>,
    pub(super) calls: AtomicUsize,
}

impl RecoveryAuthority {
    fn new(answer: AgentAuthorizationRevision) -> Arc<Self> {
        Arc::new(Self {
            first: Mutex::new(Ok(answer)),
            refresh: Mutex::new(None),
            calls: AtomicUsize::new(0),
        })
    }

    pub(super) fn set_refresh(
        &self,
        next: Result<AgentAuthorizationRevision, CommandAuthorizationError>,
    ) {
        *self.refresh.lock().unwrap() = Some(next);
    }
}

#[async_trait]
impl AgentCommandAdmissionAuthority for RecoveryAuthority {
    async fn command_admission_authority(
        &self,
        _context: &CallerContext,
        _credential: &str,
        _owner: &AgentOwner,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        if call > 0 {
            if let Some(next) = self.refresh.lock().unwrap().take() {
                return next;
            }
        }
        self.first.lock().unwrap().clone()
    }
}

#[async_trait]
impl OrganizationAuthority for RecoveryAuthority {
    async fn organization_context(
        &self,
        caller: &Caller,
        _credential: &str,
        org: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        let mut ctx = caller_context(caller.subject.as_str(), None);
        let now = SystemTime::now();
        ctx.memberships.push(OrganizationMembership::new(
            ctx.credential.clone(),
            org.clone(),
            OrganizationRole::Admin,
            now,
            now + MAX_MEMBERSHIP_AGE,
        )?);
        Ok(ctx)
    }

    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        Ok(Vec::new())
    }
}

#[async_trait]
impl ResourceAccessStore for RecoveryStore {
    async fn organization_sandboxes(
        &self,
        organization: &SubjectId,
        query: &OwnerSandboxQuery,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        self.inner.organization_sandboxes(organization, query).await
    }

    async fn shared_sandboxes(
        &self,
        recipient: &SubjectId,
        organizations: &[SubjectId],
        query: &OwnerSandboxQuery,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        self.inner
            .shared_sandboxes(recipient, organizations, query)
            .await
    }

    async fn organization_agents(
        &self,
        organization: &SubjectId,
        query: &AgentListQuery,
        page: &PageRequest,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        self.inner
            .organization_agents(organization, query, page)
            .await
    }

    async fn resource_access_snapshot(
        &self,
        target: &ResourceTarget,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessStoreError> {
        let trigger = {
            let mut slot = self.snapshot_hook.lock().unwrap();
            match slot.as_mut() {
                Some((skip, _)) if *skip > 0 => {
                    *skip -= 1;
                    None
                }
                Some(_) => slot.take().map(|(_, mutation)| mutation),
                None => None,
            }
        };
        if let Some(mutation) = trigger {
            match mutation {
                SnapshotMutation::PolicyDrift => {
                    mutate_share(&self.inner, "policy-drift", ShareMode::View, None).await;
                }
                SnapshotMutation::RevokeShare(share) => {
                    mutate_share(
                        &self.inner,
                        "revoke-share",
                        ShareMode::OrgRoles,
                        Some(*share),
                    )
                    .await;
                }
            }
        }
        self.inner.resource_access_snapshot(target).await
    }
}

#[async_trait]
impl ResourceShareStore for RecoveryStore {
    async fn share_mutation_receipt(
        &self,
        operation_id: &str,
    ) -> Result<Option<ShareMutationReceipt>, ResourceAccessStoreError> {
        self.inner.share_mutation_receipt(operation_id).await
    }

    async fn mutate_share(
        &self,
        request: ShareMutation,
    ) -> Result<ShareMutationReceipt, ResourceAccessStoreError> {
        self.inner.mutate_share(request).await
    }

    async fn resource_share(
        &self,
        id: &str,
    ) -> Result<Option<ResourceShare>, ResourceAccessStoreError> {
        self.inner.resource_share(id).await
    }
}

#[async_trait]
impl AgentCommandStore for RecoveryStore {
    async fn reserve_command(
        &self,
        request: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        self.reserve_calls.fetch_add(1, Ordering::SeqCst);
        let mutation = self.known_aborted_on_next.lock().unwrap().take();
        if let Some(mutation) = mutation {
            match mutation {
                RefreshMutation::None => {}
                RefreshMutation::StopAgent => {
                    let mut agent = self
                        .inner
                        .get_agent(&AgentId("agent".into()))
                        .await
                        .unwrap()
                        .unwrap();
                    let rev = agent.revision;
                    agent.requested_stop_reason = Some(AgentStopReason::Owner);
                    agent.revision += 1;
                    self.inner.save_agent(rev, agent).await.unwrap();
                }
                RefreshMutation::ActiveTurnChange => {
                    let mut agent = self
                        .inner
                        .get_agent(&AgentId("agent".into()))
                        .await
                        .unwrap()
                        .unwrap();
                    let rev = agent.revision;
                    agent.status = AgentStatus::Working;
                    agent.conversation.active_turn = Some(2);
                    agent.revision += 1;
                    self.inner.save_agent(rev, agent).await.unwrap();
                }
                RefreshMutation::PolicyDrift => {
                    // Let reserve_with_model_credit's post-write fence finish, then drift before refresh prepare().
                    *self.snapshot_hook.lock().unwrap() = Some((1, SnapshotMutation::PolicyDrift));
                }
                RefreshMutation::RevokeShare(share) => {
                    *self.snapshot_hook.lock().unwrap() =
                        Some((1, SnapshotMutation::RevokeShare(share)));
                }
                RefreshMutation::Sleep(duration) => {
                    tokio::time::sleep(duration).await;
                }
            }
            return Err(CommandLedgerError::KnownAborted);
        }
        self.inner.reserve_command(request).await
    }

    async fn get_admitted_command(
        &self,
        scope: &str,
        key_sha256: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        self.read_calls.fetch_add(1, Ordering::SeqCst);
        let hook = self.read_admitted_hook.lock().unwrap().take();
        let record = self.inner.get_admitted_command(scope, key_sha256).await?;
        if let Some(hook) = hook {
            match hook {
                ReadHook::MutatePolicy => {
                    mutate_share(&self.inner, "fence-drift", ShareMode::View, None).await;
                }
                ReadHook::Sleep(duration) => {
                    tokio::time::sleep(duration).await;
                }
            }
        }
        Ok(record)
    }

    async fn get_command(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        self.inner.get_command(id).await
    }

    async fn get_response_command(
        &self,
        id: &AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        self.inner.get_response_command(id).await
    }
}
