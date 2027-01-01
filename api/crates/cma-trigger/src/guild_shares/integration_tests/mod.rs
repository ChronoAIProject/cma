//! Commands admitted under a Guild launch grant, on the in-memory stores.
//! Reserving such a command and taking its start are transactions of the
//! database-backed store and are proved against a real database. These
//! tests cover the rules around those two transactions.
use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
mod recording;
use crate::guild_shares::{
    launch::{
        refusal, GuildLaunchAccess, GuildLaunchCommandAuthorizer, GuildLaunchEndReason,
        GuildLaunchGrant, GuildLaunchGrantId, GuildLaunchGrantState, GuildLaunchGrantStore,
        GuildLaunchPolicy, GuildLaunchService, GuildLaunchStartError, GuildLaunchUse,
        GuildLaunchUseId, GuildLaunchUseState, InMemoryGuildLaunchGrantStore,
        InMemoryGuildLaunchMarkStore, InMemoryGuildLaunchUseStore,
    },
    GuildShare, GuildShareId, GuildShareService, GuildShareState, GuildShareStore,
    InMemoryGuildShareStore, StoredAgents,
};
use async_trait::async_trait;
use cma_conversation_service::agent_command_service::AgentCommandService;
use layer2_core::account_deletion::{AccountDeletionError, AccountStanding, AvailableAccounts};
use layer2_core::account_presence::KnownAccounts;
use layer2_core::{
    ids::{AgentCommandId, AgentResponseId},
    resource_access::*,
    sandbox::{
        agent_io::*,
        command_test_support::{caller, context, execution_fixture, insert_hierarchy, queue},
        store::{AgentStore, InMemorySandboxStore, SandboxMutationGuard},
        *,
    },
    AgentId, Caller, Capability, SubjectId,
};
use std::num::NonZeroU32;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, SystemTime},
};

const GRANTED: &str = "2026-12-23T10:00:00Z";
const SOON: &str = "2026-12-23T12:00:00Z";
const EXPIRES: &str = "2026-12-30T10:00:00Z";
const WORKSPACE: &str = "gws_alpha";

fn policy() -> GuildLaunchPolicy {
    GuildLaunchPolicy {
        enabled: true,
        daily_limit: NonZeroU32::new(5),
        total_limit: NonZeroU32::new(20),
    }
}

struct Erasing;
#[async_trait]
impl AccountStanding for Erasing {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        Ok(true)
    }
}

/// Stands for every authorizer a command had before launch grants existed.
#[derive(Default)]
struct Others(AtomicUsize);
#[async_trait]
impl AgentCommandAuthorizer for Others {
    async fn authorize_command(
        &self,
        _: &AgentCommandEnvelope,
    ) -> Result<Caller, CommandAuthorizationError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(caller("owner", true))
    }
}

struct Launches {
    store: Arc<InMemorySandboxStore>,
    access: ResourceAccessService,
    commands: Arc<AgentCommandService>,
    agent: Agent,
    shares: Arc<InMemoryGuildShareStore>,
    grants: Arc<InMemoryGuildLaunchGrantStore>,
    uses: Arc<InMemoryGuildLaunchUseStore>,
    marks: Arc<InMemoryGuildLaunchMarkStore>,
    /// Who can still sign in. Everyone, until a test says otherwise.
    accounts: Arc<KnownAccounts>,
    share: GuildShare,
    grant: GuildLaunchGrant,
}

impl Launches {
    /// The owner's ready Agent, shared with a Guild workspace, under an
    /// active grant nothing has started on yet.
    async fn new() -> Self {
        let (store, access, authority, agent) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
        let share = GuildShare {
            share_id: GuildShareId::generate(),
            owner: agent.owner.clone(),
            guild_workspace_id: WORKSPACE.into(),
            current_agent_id: agent.id.clone(),
            agent_lineage: vec![agent.id.clone()],
            state: GuildShareState::Active,
            mapping_version: 1,
            created_at: GRANTED.into(),
            updated_at: GRANTED.into(),
        };
        let shares = Arc::new(InMemoryGuildShareStore::default());
        shares.insert(&share).await.unwrap();
        let grants = Arc::new(InMemoryGuildLaunchGrantStore::default());
        grants.set_now(SOON);
        let grant = GuildLaunchGrant {
            grant_id: GuildLaunchGrantId::generate(),
            owner: share.owner.clone(),
            guild_workspace_id: WORKSPACE.into(),
            share_id: share.share_id.clone(),
            agent_id: agent.id.clone(),
            mapping_version: 1,
            access: GuildLaunchAccess::Owner,
            state: GuildLaunchGrantState::Active,
            end: None,
            granted_at: GRANTED.into(),
            expires_at: EXPIRES.into(),
            used_total: 0,
            usage_day: GRANTED[..10].into(),
            used_today: 0,
            admission_fence: 0,
            key_sha256: layer2_core::document_artifacts::digest(b"grant-key"),
            owner_last_disabled_ms: None,
        };
        Self {
            commands: AgentCommandService::new(store.clone(), Arc::new(access.clone()), authority),
            store,
            access,
            agent,
            shares,
            marks: Arc::new(InMemoryGuildLaunchMarkStore::over(grants.clone())),
            grants,
            uses: Arc::default(),
            accounts: Arc::default(),
            share,
            grant,
        }
    }

    async fn granted() -> Self {
        let launches = Self::new().await;
        launches.grants.insert(&launches.grant).await.unwrap();
        launches
    }

    /// A grant that has already taken some starts today.
    async fn used(used_today: u64, used_total: u64) -> Self {
        let mut launches = Self::new().await;
        launches.grant.used_today = used_today;
        launches.grant.used_total = used_total;
        launches.grants.insert(&launches.grant).await.unwrap();
        launches
    }

    fn service(
        &self,
        policy: GuildLaunchPolicy,
        standing: Arc<dyn AccountStanding>,
    ) -> Arc<GuildLaunchService> {
        Arc::new(GuildLaunchService::new(
            Arc::new(GuildShareService::new(
                self.shares.clone(),
                Arc::new(StoredAgents(self.store.clone())),
                standing.clone(),
                true,
            )),
            self.grants.clone(),
            self.uses.clone(),
            self.marks.clone(),
            standing,
            self.accounts.clone(),
            self.commands.clone(),
            self.store.clone(),
            policy,
        ))
    }

    fn serving(&self) -> Arc<GuildLaunchService> {
        self.service(policy(), Arc::new(AvailableAccounts))
    }

    async fn admit_run(&self, key: &str) -> Result<GuildLaunchUse, GuildLaunchStartError> {
        self.serving()
            .admit_run(
                &self.share.share_id,
                WORKSPACE,
                key,
                "Run the nightly task.",
            )
            .await
    }

    /// The share as the owner changed it after granting: a later version.
    async fn share_moved_on(&self, state: GuildShareState) {
        let mut next = self.share.clone();
        next.state = state;
        next.mapping_version += 1;
        self.shares.replace(1, &next).await.unwrap();
    }

    /// An earlier Agent of the share that has not finished its work.
    async fn previous_agent_is_working(&self) {
        let previous = insert_hierarchy(
            &self.store,
            "previous-agent",
            "previous-worktree",
            "previous-workspace",
            "previous-sandbox",
            "owner",
            AgentStatus::Working,
        )
        .await;
        // Written at the same version: the grant was given for the share
        // as it stands, replacement included.
        let mut next = self.share.clone();
        next.agent_lineage = vec![previous.id, self.agent.id.clone()];
        self.shares.replace(1, &next).await.unwrap();
    }

    /// A waiting command exactly as the grant's admission records one.
    async fn queued(&self) -> AdmittedAgentCommand {
        let mut command = queue(&self.store, &self.agent, "owner", "guild-run").await;
        command.receipt.envelope.authorization = self.grant.command_authority();
        assert!(self.grant.admits(&command.receipt.envelope));
        command
    }

    fn authorizer(
        &self,
        launches: Arc<GuildLaunchService>,
    ) -> (GuildLaunchCommandAuthorizer, Arc<Others>) {
        let others = Arc::new(Others::default());
        (
            GuildLaunchCommandAuthorizer::new(launches, others.clone()),
            others,
        )
    }

    /// No command waits for the Agent and the grant counted nothing.
    async fn nothing_was_queued(&self) {
        let now = SystemTime::now();
        let waiting = self
            .store
            .claim_next_command(CommandClaimRequest {
                agent_id: self.agent.id.clone(),
                holder: "worker".into(),
                now: layer2_core::rfc3339_at(now),
                expires_at: layer2_core::rfc3339_at(now + Duration::from_secs(30)),
            })
            .await
            .unwrap();
        assert_eq!(waiting, None);
        let stored = self.grants.get(&self.grant.grant_id).await.unwrap();
        assert!(stored.is_none_or(|stored| stored == self.grant));
    }
}

fn revoked<T>(result: Result<T, ResourceCommandAuthorizationError>) -> bool {
    matches!(
        result,
        Err(ResourceCommandAuthorizationError::Custody(
            CommandAuthorizationError::Revoked
        ))
    )
}

fn unavailable<T>(result: Result<T, ResourceCommandAuthorizationError>) -> bool {
    matches!(
        result,
        Err(ResourceCommandAuthorizationError::Custody(
            CommandAuthorizationError::Unavailable
        ))
    )
}

async fn finally_refused(launches: &Launches, service: &GuildLaunchService, code: &str) {
    let share = &launches.share.share_id;
    let refused = service
        .admit_run(share, WORKSPACE, "run-1", "Run the nightly task.")
        .await
        .unwrap();
    assert_eq!(refused.state, GuildLaunchUseState::Refused, "{code}");
    assert_eq!(refused.refusal.as_deref(), Some(code));
    assert_eq!((&refused.command_id, refused.turn_sequence), (&None, None));
    assert_eq!(refused.settled_at.as_deref(), Some(SOON));
    // The key keeps this answer, even from a service that would admit it
    // and whatever message it is presented with.
    let again = launches
        .serving()
        .admit_run(share, WORKSPACE, "run-1", "Another task.")
        .await;
    assert_eq!(again, Ok(refused.clone()), "{code}");
    assert_eq!(launches.uses.rows(), vec![refused]);
    launches.nothing_was_queued().await;
}

#[tokio::test]
async fn a_run_key_is_refused_for_good_when_no_grant_can_take_it() {
    let launches = Launches::new().await;
    finally_refused(&launches, &launches.serving(), refusal::NOT_GRANTED).await;

    let launches = Launches::granted().await;
    let refused = launches
        .serving()
        .admit_run(&launches.share.share_id, "gws_other", "run-1", "Run it.")
        .await
        .unwrap();
    assert_eq!(
        refused.refusal.as_deref(),
        Some(refusal::WORKSPACE_MISMATCH)
    );
    launches.nothing_was_queued().await;

    let launches = Launches::granted().await;
    launches.share_moved_on(GuildShareState::Cancelled).await;
    finally_refused(&launches, &launches.serving(), refusal::SHARE_NOT_ACTIVE).await;

    // The share moved to a later version and the grant still reads active.
    let launches = Launches::granted().await;
    launches.share_moved_on(GuildShareState::Active).await;
    finally_refused(&launches, &launches.serving(), refusal::GRANT_MISMATCH).await;

    let launches = Launches::granted().await;
    launches.grants.set_now(EXPIRES);
    let expired = launches
        .serving()
        .admit_run(&launches.share.share_id, WORKSPACE, "run-1", "Run it.")
        .await
        .unwrap();
    assert_eq!(expired.refusal.as_deref(), Some(refusal::GRANT_EXPIRED));
    launches.nothing_was_queued().await;

    let launches = Launches::used(0, 20).await;
    finally_refused(&launches, &launches.serving(), refusal::TOTAL_LIMIT_REACHED).await;

    let launches = Launches::granted().await;
    let erasing = launches.service(policy(), Arc::new(Erasing));
    finally_refused(&launches, &erasing, refusal::ACCOUNT_DELETION).await;
}

#[tokio::test]
async fn a_run_key_stays_unanswered_while_it_may_yet_be_taken() {
    let launches = Launches::granted().await;
    let off = GuildLaunchPolicy {
        enabled: false,
        ..policy()
    };
    let unlimited = GuildLaunchPolicy {
        daily_limit: None,
        ..policy()
    };
    let share = &launches.share.share_id;
    for (policy, expected) in [
        (off, GuildLaunchStartError::Disabled),
        (unlimited, GuildLaunchStartError::LimitsUnconfigured),
    ] {
        let service = launches.service(policy, Arc::new(AvailableAccounts));
        assert_eq!(
            service
                .admit_run(share, WORKSPACE, "run-1", "Run it.")
                .await,
            Err(expected)
        );
    }
    let service = launches.serving();
    for key in ["", "two words"] {
        assert_eq!(
            service.admit_run(share, WORKSPACE, key, "Run it.").await,
            Err(GuildLaunchStartError::Invalid("invalid run key"))
        );
    }
    assert_eq!(
        service.admit_run(share, WORKSPACE, "run-1", "  ").await,
        Err(GuildLaunchStartError::Invalid("invalid message"))
    );
    assert_eq!(
        service
            .admit_run(&GuildShareId::generate(), WORKSPACE, "run-1", "Run it.")
            .await,
        Err(GuildLaunchStartError::ShareNotFound)
    );

    // Today's starts are used up: the key may be presented again tomorrow.
    let spent = Launches::used(5, 5).await;
    assert_eq!(
        spent.admit_run("run-1").await,
        Err(GuildLaunchStartError::DailyLimitReached {
            retry_at: "2026-12-24T00:00:00Z".into()
        })
    );
    spent.grants.set_now("2026-12-24T00:00:00Z");
    // The in-memory command store takes no launch, so the answer is unknown.
    assert_eq!(
        spent.admit_run("run-1").await,
        Err(GuildLaunchStartError::Unavailable)
    );

    // The share's one launch that has not finished holds it.
    let busy = Launches::granted().await;
    let waiting = busy.queued().await;
    busy.uses.put(GuildLaunchUse::admitted(
        GuildLaunchUseId::generate(),
        &busy.grant,
        "run-0",
        waiting.receipt.envelope.command_id.clone(),
        waiting.receipt.response_id.clone().unwrap(),
        SOON,
    ));
    assert_eq!(
        busy.admit_run("run-1").await,
        Err(GuildLaunchStartError::Busy)
    );

    let handover = Launches::granted().await;
    handover.previous_agent_is_working().await;
    assert_eq!(
        handover.admit_run("run-1").await,
        Err(GuildLaunchStartError::HandoverPending)
    );

    for launches in [&launches, &spent, &handover] {
        assert_eq!(launches.uses.rows(), vec![]);
    }
    assert_eq!(busy.uses.rows().len(), 1);
}

#[tokio::test]
async fn the_in_memory_command_store_reserves_nothing_under_a_grant() {
    let launches = Launches::granted().await;
    assert_eq!(
        launches.admit_run("run-1").await,
        Err(GuildLaunchStartError::Unavailable)
    );
    assert_eq!(launches.uses.rows(), vec![]);
    launches.nothing_was_queued().await;

    // Nor may any other admission path carry a grant's authority.
    let target = ResourceTarget::Agent {
        agent_id: launches.agent.id.clone(),
    };
    let snapshot = launches
        .store
        .resource_access_snapshot(&target)
        .await
        .unwrap();
    let now = SystemTime::now();
    let command = AgentCommand::message("Run the nightly task.");
    let reservation = CommandReservation {
        binding: None,
        envelope: AgentCommandEnvelope {
            continuation: None,
            schema_version: AGENT_IO_SCHEMA_VERSION,
            command_id: AgentCommandId::generate(),
            agent_id: launches.agent.id.clone(),
            owner: snapshot.scope(&target).unwrap().owner,
            actor: context("owner").actor,
            source: AgentCommandSource {
                kind: AgentSourceKind::Api,
                reference: "test".into(),
            },
            correlation_id: "test".into(),
            request_fingerprint: command.fingerprint().unwrap(),
            authorization: launches.grant.command_authority(),
            command,
        },
        key_sha256: command_key_digest("run-1").unwrap(),
        response_id: Some(AgentResponseId::generate()),
        admitted_at: layer2_core::rfc3339_at(now),
        queue_deadline: layer2_core::rfc3339_at(now + Duration::from_secs(300)),
        queue_capacity: 16,
        expected_agent_revision: launches.agent.revision,
        parent: SandboxMutationGuard::capture(&snapshot.lineage.sandbox),
        policy: snapshot.fence(),
        authority_deadline: None,
        admission_audit: None,
    };
    assert!(launches.grant.admits(&reservation.envelope));
    assert_eq!(
        launches.store.reserve_command(reservation).await,
        Err(CommandLedgerError::NotAdmissible)
    );
    launches.nothing_was_queued().await;
}

#[tokio::test]
async fn a_grant_admits_only_a_plain_appended_message_in_the_owners_name() {
    let launches = Launches::granted().await;
    let admitted = launches.queued().await.receipt.envelope;
    assert!(admitted.has_guild_launch_authority());
    assert_eq!(
        admitted.guild_launch_grant(),
        Some(launches.grant.grant_id.as_str())
    );
    assert_eq!(
        admitted.authorization.authority_id,
        format!("guild-launch:{}", launches.grant.grant_id)
    );
    assert_eq!(admitted.authorization.grant_revision, Some(1));

    let changed = |change: &dyn Fn(&mut AgentCommandEnvelope)| {
        let mut envelope = admitted.clone();
        change(&mut envelope);
        launches.grant.admits(&envelope)
    };
    assert!(changed(&|_| {}));
    // Another grant's command, or one given for another version of the share.
    assert!(!changed(&|envelope| {
        envelope.authorization.authority_id =
            format!("guild-launch:{}", GuildLaunchGrantId::generate());
    }));
    assert!(!changed(&|envelope| envelope
        .authorization
        .grant_revision = Some(2)));
    assert!(!changed(&|envelope| envelope
        .authorization
        .policy_revision = 2));
    assert!(!changed(&|envelope| envelope
        .authorization
        .grant_revision = None));
    assert!(!changed(&|envelope| envelope
        .authorization
        .replay_principal =
        Some("replay-owner".into())));
    assert!(!changed(
        &|envelope| envelope.source.kind = AgentSourceKind::UserInterface
    ));
    assert!(!changed(&|envelope| {
        envelope.authorization.authority_id = "exact-personal-custody".into();
    }));
    assert!(!changed(
        &|envelope| envelope.agent_id = AgentId("other-agent".into())
    ));
    assert!(!changed(&|envelope| {
        envelope.actor = AgentActor::Human {
            subject: SubjectId::new("owner"),
        };
    }));
    assert!(!changed(&|envelope| {
        envelope.actor = AgentActor::Api {
            subject: SubjectId::new("owner"),
            delegation_id: Some("delegated".into()),
        };
    }));
    assert!(!changed(&|envelope| {
        envelope.owner = AgentOwner::Person {
            subject: SubjectId::new("other"),
        };
    }));
    assert!(!changed(&|envelope| {
        envelope.owner = AgentOwner::Organization {
            subject: SubjectId::new("owner"),
        };
    }));
    assert!(!changed(&|envelope| {
        envelope.actor = AgentActor::Api {
            subject: SubjectId::new("other"),
            delegation_id: None,
        };
    }));
    // Nothing that reaches into a running turn or jumps the queue.
    assert!(!changed(&|envelope| {
        envelope.command = AgentCommand::Steer {
            input: AgentInput::text("Do something else."),
        };
    }));
    assert!(!changed(
        &|envelope| envelope.command = AgentCommand::Interrupt
    ));
    assert!(!changed(&|envelope| {
        let AgentCommand::Message { order, .. } = &mut envelope.command else {
            unreachable!()
        };
        *order = AgentInputOrder::AfterTurn {
            turn_sequence: None,
        };
    }));
    assert!(!changed(&|envelope| {
        let AgentCommand::Message { metadata, .. } = &mut envelope.command else {
            unreachable!()
        };
        metadata.insert("model".into(), "other".into());
    }));
    assert!(!changed(&|envelope| {
        let AgentCommand::Message { input, .. } = &mut envelope.command else {
            unreachable!()
        };
        input.content.push(AgentContent::Attachment {
            reference: AgentAttachmentReference {
                id: "attachment-1".into(),
                sha256: "a".repeat(64),
                media_type: "text/plain".into(),
                size_bytes: 1,
            },
        });
    }));
    assert!(!changed(&|envelope| {
        let AgentCommand::Message { input, .. } = &mut envelope.command else {
            unreachable!()
        };
        input.task_acceptance = Some(
            layer2_core::sandbox::task_acceptance::TaskAcceptanceIntent {
                version: 1,
                action: layer2_core::sandbox::task_acceptance::TaskAcceptanceAction::Declare {
                    requirements: Vec::new(),
                },
            },
        );
    }));
}

#[tokio::test]
async fn a_waiting_guild_command_is_judged_again_by_its_grant_alone() {
    let launches = Launches::granted().await;
    let command = launches.queued().await;
    let envelope = &command.receipt.envelope;
    let (authorizer, others) = launches.authorizer(launches.serving());

    // The grant never lends the owner out as a caller.
    assert_eq!(
        authorizer.authorize_command(envelope).await,
        Err(CommandAuthorizationError::Revoked)
    );
    let execution = authorizer
        .authorize_resource_command(&launches.access, envelope)
        .await
        .unwrap();
    assert_eq!(execution.caller().subject, launches.agent.owner);
    assert!(!execution
        .caller()
        .authorization
        .allows(Capability::UseOwnSandboxes));
    assert!(matches!(
        authorizer
            .authorize_queued_command(&launches.access, &command)
            .await,
        Ok(QueuedCommandAuthorization::Execute(_))
    ));
    assert_eq!(others.0.load(Ordering::SeqCst), 0);

    // Every other command goes where it always went.
    let plain = queue(&launches.store, &launches.agent, "owner", "plain").await;
    authorizer
        .authorize_resource_command(&launches.access, &plain.receipt.envelope)
        .await
        .unwrap();
    assert_eq!(others.0.load(Ordering::SeqCst), 1);

    // A command that is not what the grant admits has no authority at all.
    for change in [
        (&|envelope: &mut AgentCommandEnvelope| {
            envelope.authorization.authority_id =
                format!("guild-launch:{}", GuildLaunchGrantId::generate());
        }) as &dyn Fn(&mut AgentCommandEnvelope),
        &|envelope| envelope.authorization.grant_revision = Some(2),
        &|envelope| {
            envelope.actor = AgentActor::Human {
                subject: SubjectId::new("owner"),
            };
        },
    ] {
        let mut other = envelope.clone();
        change(&mut other);
        assert!(revoked(
            authorizer
                .authorize_resource_command(&launches.access, &other)
                .await
        ));
    }

    // Switched off, or without limits, nothing may start.
    for policy in [
        GuildLaunchPolicy {
            enabled: false,
            ..policy()
        },
        GuildLaunchPolicy {
            total_limit: None,
            ..policy()
        },
    ] {
        let (authorizer, _) =
            launches.authorizer(launches.service(policy, Arc::new(AvailableAccounts)));
        assert!(revoked(
            authorizer
                .authorize_queued_command(&launches.access, &command)
                .await
        ));
    }
}

#[tokio::test]
async fn a_waiting_guild_command_does_not_start_after_its_grant_stopped_covering_it() {
    // Revoked by the owner.
    let launches = Launches::granted().await;
    let command = launches.queued().await;
    let (authorizer, _) = launches.authorizer(launches.serving());
    launches
        .grants
        .end(&launches.grant.grant_id, GuildLaunchEndReason::Revoked)
        .await
        .unwrap();
    assert!(revoked(
        authorizer
            .authorize_queued_command(&launches.access, &command)
            .await
    ));
    assert!(revoked(
        authorizer
            .authorize_command_revival(&launches.access, &command)
            .await
    ));

    // The share moved on while the grant still reads active.
    for state in [GuildShareState::Active, GuildShareState::Cancelled] {
        let launches = Launches::granted().await;
        let command = launches.queued().await;
        let (authorizer, _) = launches.authorizer(launches.serving());
        launches.share_moved_on(state).await;
        assert_eq!(
            launches
                .grants
                .active(&launches.share.share_id)
                .await
                .unwrap(),
            Some(launches.grant.clone())
        );
        assert!(revoked(
            authorizer
                .authorize_queued_command(&launches.access, &command)
                .await
        ));
    }

    // Expired on the store's clock.
    let launches = Launches::granted().await;
    let command = launches.queued().await;
    let (authorizer, _) = launches.authorizer(launches.serving());
    launches.grants.set_now(EXPIRES);
    assert!(revoked(
        authorizer
            .authorize_queued_command(&launches.access, &command)
            .await
    ));

    // Out of starts, for the day or for good.
    for (used_today, used_total) in [(5, 5), (0, 20)] {
        let launches = Launches::used(used_today, used_total).await;
        let command = launches.queued().await;
        let (authorizer, _) = launches.authorizer(launches.serving());
        assert!(revoked(
            authorizer
                .authorize_queued_command(&launches.access, &command)
                .await
        ));
    }

    // The previous Agent still works: not yet, but not never.
    let launches = Launches::granted().await;
    let command = launches.queued().await;
    let (authorizer, _) = launches.authorizer(launches.serving());
    launches.previous_agent_is_working().await;
    assert!(unavailable(
        authorizer
            .authorize_queued_command(&launches.access, &command)
            .await
    ));
}

#[tokio::test]
async fn a_grants_command_authority_cannot_be_borrowed_for_other_commands() {
    let launches = Launches::granted().await;
    // The owner's own path does not run a grant's command, and a grant's
    // path runs nothing else.
    let command = launches.queued().await;
    let personal = Others::default();
    assert!(matches!(
        personal
            .authorize_resource_command(&launches.access, &command.receipt.envelope)
            .await,
        Err(ResourceCommandAuthorizationError::Resource(
            ResourceAccessError::Access(AccessError::NotFound)
        ))
    ));
    let plain = queue(&launches.store, &launches.agent, "owner", "plain").await;
    assert!(matches!(
        launches
            .access
            .authorize_guild_grant_execution(&launches.grant, &plain.receipt.envelope)
            .await,
        Err(ResourceAccessError::Access(AccessError::NotFound))
    ));
    // Under a grant's authority only its message and its interrupt run:
    // no steering and no answer to an approval.
    for other in [
        AgentCommand::Steer {
            input: AgentInput::text("Do something else."),
        },
        AgentCommand::AnswerApproval {
            approval_id: "approval".into(),
            decision: AgentApprovalDecision::Allow,
        },
    ] {
        let mut envelope = command.receipt.envelope.clone();
        envelope.request_fingerprint = other.fingerprint().unwrap();
        envelope.command = other;
        assert!(matches!(
            launches
                .access
                .authorize_guild_grant_execution(&launches.grant, &envelope)
                .await,
            Err(ResourceAccessError::Access(AccessError::NotFound))
        ));
    }
}

#[tokio::test]
async fn the_owner_cannot_edit_send_now_or_cancel_what_guild_queued() {
    let launches = Launches::granted().await;
    let plain = queue(&launches.store, &launches.agent, "owner", "plain").await;
    let guild = launches.queued().await;
    let actor = context("owner").actor;
    let now = layer2_core::now_rfc3339();

    let own = QueuedInputView::for_actor(&plain, &actor, &now).unwrap();
    assert!(own.editable && own.send_now_eligible);
    assert!(queued_input_editable_actor(&plain));
    assert!(queued_cancellation_eligible(&plain));

    let sent = QueuedInputView::for_actor(&guild, &actor, &now).unwrap();
    assert!(!sent.editable && !sent.send_now_eligible);
    assert!(!queued_input_editable_actor(&guild));
    assert!(!queued_cancellation_eligible(&guild));
}

#[tokio::test]
async fn a_turn_begun_for_guild_takes_no_more_input_but_can_be_interrupted() {
    let launches = Launches::granted().await;
    let plain = queue(&launches.store, &launches.agent, "owner", "plain").await;
    let guild = launches.queued().await;
    let steer = AgentCommand::Steer {
        input: AgentInput::text("Do something else."),
    };
    assert!(!steerable(&steer, &guild));
    assert!(steerable(&AgentCommand::Interrupt, &guild));
    assert!(steerable(&steer, &plain));
    assert!(steerable(&AgentCommand::Interrupt, &plain));
}

#[tokio::test]
async fn a_use_settles_by_what_became_of_its_command() {
    let launches = Launches::granted().await;
    let command = launches.queued().await;
    let admitted = GuildLaunchUse::admitted(
        GuildLaunchUseId::generate(),
        &launches.grant,
        "run-1",
        command.receipt.envelope.command_id.clone(),
        command.receipt.response_id.clone().unwrap(),
        GRANTED,
    );
    admitted.validate().unwrap();
    assert!(admitted.state.open());
    let became = |record: &GuildLaunchUse, status, failure: Option<CommandFailureCode>| {
        let mut command = command.clone();
        command.status = status;
        command.work.failure = failure.map(|code| CommandFailure {
            code,
            at: SOON.into(),
        });
        record.settled(&command, SOON)
    };
    // Still waiting or running: nothing to settle.
    for status in [
        AgentResponseStatus::Queued,
        AgentResponseStatus::InProgress,
        AgentResponseStatus::WaitingAction,
    ] {
        assert_eq!(became(&admitted, status, None), None);
    }
    // It never took a turn: nothing started, and the reason is kept.
    let refused = became(
        &admitted,
        AgentResponseStatus::Failed,
        Some(CommandFailureCode::AuthorityRevoked),
    )
    .unwrap();
    refused.validate().unwrap();
    assert_eq!(refused.state, GuildLaunchUseState::Refused);
    assert_eq!(refused.refusal.as_deref(), Some("authority_revoked"));
    assert_eq!(refused.turn_sequence, None);
    assert_eq!(refused.settled_at.as_deref(), Some(SOON));
    let timed_out = became(
        &admitted,
        AgentResponseStatus::Failed,
        Some(CommandFailureCode::QueueTimeout),
    )
    .unwrap();
    assert_eq!(timed_out.refusal.as_deref(), Some("queue_timeout"));
    let withdrawn = became(&admitted, AgentResponseStatus::Cancelled, None).unwrap();
    assert_eq!(withdrawn.state, GuildLaunchUseState::Refused);
    assert_eq!(withdrawn.refusal.as_deref(), Some("command_not_started"));

    let mut started = admitted.clone();
    started.state = GuildLaunchUseState::Started;
    started.turn_sequence = Some(7);
    started.started_at = Some(SOON.into());
    started.validate().unwrap();
    let ended = became(&started, AgentResponseStatus::Completed, None).unwrap();
    ended.validate().unwrap();
    assert_eq!(ended.state, GuildLaunchUseState::Ended);
    assert_eq!(
        (ended.turn_sequence, ended.refusal.as_ref()),
        (Some(7), None)
    );
    let failed = became(
        &started,
        AgentResponseStatus::Failed,
        Some(CommandFailureCode::ExecutionFailed),
    )
    .unwrap();
    assert_eq!(failed.state, GuildLaunchUseState::Ended);
    let stopped = became(&started, AgentResponseStatus::Cancelled, None).unwrap();
    stopped.validate().unwrap();
    assert_eq!(stopped.state, GuildLaunchUseState::Stopped);

    // A settled use, or another command, changes nothing.
    assert_eq!(became(&ended, AgentResponseStatus::Cancelled, None), None);
    let other = queue(&launches.store, &launches.agent, "owner", "other").await;
    let mut finished = other;
    finished.status = AgentResponseStatus::Completed;
    assert_eq!(started.settled(&finished, SOON), None);
}

#[path = "guild_launch_ending_tests.rs"]
mod ending;
#[path = "guild_launch_owner_tests.rs"]
mod owners;
#[path = "guild_work_turn_tests.rs"]
mod turns;
