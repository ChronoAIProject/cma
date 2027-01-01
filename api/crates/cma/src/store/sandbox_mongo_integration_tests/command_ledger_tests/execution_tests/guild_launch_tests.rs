//! A shared Agent started under its owner's Guild launch grant, on a real
//! replica set. The reservation and the dispatch are the two transactions
//! that decide whether a start is taken; these tests go through both.
use cma_conversation_service::agent_command_worker::AgentCommandWorker;
use cma_conversation_domain::command_attempt::CommandAttempt;
use cma_conversation_domain::command_readiness::CommandReadiness;
use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::*;
use crate::store::{
    account_deletions::MongoAccountDeletionStore,
    guild_launch::{GRANTS, USES},
    guild_shares::COLLECTION as SHARES,
};
use cma_trigger::guild_shares::{
    launch::{
        refusal, GuildLaunchAdmission, GuildLaunchCommandAuthorizer, GuildLaunchGrant,
        GuildLaunchGrantRequest, GuildLaunchGrantService, GuildLaunchGrantStore, GuildLaunchPolicy,
        GuildLaunchService, GuildLaunchStartError, GuildLaunchUse, GuildLaunchUseId,
        GuildLaunchUseState,
    },
    GuildShare, GuildShareService, StoredAgents,
};

use layer2_core::{
    account_deletion::{AccountDeletionStore, AccountStanding, AvailableAccounts},
    account_presence::KnownAccounts,
    sandbox::lifecycle::MajorOpKind,
};
use layer3_adapter::{ConversationUpdate, PromptResponse, TurnStopReason};
use mongodb::Database;
use std::num::NonZeroU32;

const WORKSPACE: &str = "gws_alpha";
const TASK: &str = "Run the nightly task.";
/// Where a stored command keeps the authority it was admitted under.
const AUTHORITY: &str = "record.receipt.envelope.authorization.authority_id";

fn limits(daily: u32, total: u32) -> GuildLaunchPolicy {
    GuildLaunchPolicy {
        enabled: true,
        daily_limit: NonZeroU32::new(daily),
        total_limit: NonZeroU32::new(total),
    }
}

/// A time `seconds` away from this machine's clock, which the disposable
/// database shares.
fn at(seconds: i64) -> String {
    let offset = Duration::from_secs(seconds.unsigned_abs());
    let now = SystemTime::now();
    layer2_core::rfc3339_at(if seconds < 0 {
        now - offset
    } else {
        now + offset
    })
}

fn day(seconds: i64) -> String {
    at(seconds)[..10].to_owned()
}

/// How long an admitted command may wait for its turn, in seconds.
fn may_wait(command: &AdmittedAgentCommand) -> u64 {
    let seconds = |stamp: &str| layer2_core::seconds_from_rfc3339(stamp).unwrap();
    seconds(&command.queue_deadline) - seconds(&command.receipt.admitted_at)
}

/// A launch asks nobody for the owner's credential.
struct NoCredential;
#[async_trait::async_trait]
impl AgentCommandAdmissionAuthority for NoCredential {
    async fn command_admission_authority(
        &self,
        _: &CallerContext,
        _: &str,
        _: &AgentOwner,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        panic!("a launch grant admits without the owner's credential")
    }
}

/// One control-plane process over the database: its own store handle with
/// its own configured limits, its services and its worker execution.
struct Process {
    store: Arc<MongoSandboxStore>,
    launches: Arc<GuildLaunchService>,
    authorizer: Arc<GuildLaunchCommandAuthorizer>,
    execution: Arc<crate::commands::ResourceCommandExecution>,
    personal: Arc<Authority>,
    sends: Arc<AtomicUsize>,
    /// Who can still sign in, as this process is told. Everyone, until a
    /// test says otherwise.
    accounts: Arc<KnownAccounts>,
    /// What this process judges launches by.
    policy: GuildLaunchPolicy,
}

impl Process {
    async fn open(client: &Client, name: &str, agent: &Agent, policy: GuildLaunchPolicy) -> Self {
        Self::heard(client, name, agent, policy, None).await
    }

    /// As `open`. With `input`, the runtime can be interrupted and passes
    /// on to it everything it is sent.
    async fn heard(
        client: &Client,
        name: &str,
        agent: &Agent,
        policy: GuildLaunchPolicy,
        input: Option<ConversationInputSender>,
    ) -> Self {
        let store = Arc::new(
            MongoSandboxStore::open(client, name)
                .await
                .unwrap()
                .with_guild_launch(policy),
        );
        let interruptible = input.is_some();
        let (base, personal, sends) = command_execution(
            &store,
            agent,
            Arc::new(FixedSandboxCredentialPrerequisite::Ready),
            input,
            interruptible,
        );
        let standing: Arc<dyn AccountStanding> = Arc::new(AvailableAccounts);
        let accounts = Arc::new(KnownAccounts::default());
        let launches = Arc::new(GuildLaunchService::new(
            shares(&store),
            Arc::new(store.guild_launch_grants()),
            Arc::new(store.guild_launch_uses()),
            Arc::new(store.guild_launch_marks()),
            standing,
            accounts.clone(),
            AgentCommandService::new(store.clone(), base.access.clone(), Arc::new(NoCredential)),
            store.clone(),
            policy,
        ));
        let authorizer = Arc::new(GuildLaunchCommandAuthorizer::new(
            launches.clone(),
            personal.clone(),
        ));
        let execution = Arc::new(crate::commands::ResourceCommandExecution {
            source_guard: None,
            authority: authorizer.clone(),
            access: base.access.clone(),
            store: base.store.clone(),
            operations: base.operations.clone(),
            context: base.context.clone(),
        });
        Self {
            store,
            launches,
            authorizer,
            execution,
            personal,
            sends,
            accounts,
            policy,
        }
    }

    fn sent(&self) -> usize {
        self.sends.load(Ordering::SeqCst)
    }

    async fn work(&self, holder: &str, command: &AdmittedAgentCommand) {
        AgentCommandWorker::new(self.store.clone(), self.execution.clone(), holder.into())
            .unwrap()
            .run_one(&command.receipt.envelope.command_id)
            .await
            .unwrap();
    }

    /// The waiting command, claimed and judged as a worker would have it
    /// just before it begins the turn.
    async fn judged(&self, agent: &Agent) -> (AdmittedAgentCommand, CommandExecutionAuthorization) {
        let claimed = self
            .store
            .claim_next_command(claim_request(
                agent,
                "judging-worker",
                &layer2_core::now_rfc3339(),
            ))
            .await
            .unwrap()
            .unwrap();
        let QueuedCommandAuthorization::Execute(authority) = self
            .authorizer
            .authorize_queued_command(&self.execution.access, &claimed)
            .await
            .unwrap()
        else {
            panic!("a ready Agent needs no revival");
        };
        (claimed, authority)
    }
}

fn shares(store: &Arc<MongoSandboxStore>) -> Arc<GuildShareService> {
    Arc::new(GuildShareService::new(
        Arc::new(store.guild_shares()),
        Arc::new(StoredAgents(store.clone())),
        Arc::new(AvailableAccounts),
        true,
    ))
}

/// A store handle over a world's records, with launches left as a
/// deployment has them today, that keeps every question it puts to the
/// database about the authority a stored command was admitted under.
struct Watched {
    store: MongoSandboxStore,
    asked: Arc<Mutex<Vec<Document>>>,
}

impl Watched {
    async fn open(world: &World) -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            let CommandEvent::Started(event) = event else {
                return;
            };
            if event
                .command
                .get_document("filter")
                .is_ok_and(|filter| filter.contains_key(AUTHORITY))
            {
                seen.lock().unwrap().push(event.command);
            }
        }));
        let client = Client::with_options(options).unwrap();
        let store = MongoSandboxStore::open(&client, &world.name).await.unwrap();
        Self { store, asked }
    }

    /// The questions asked since they were last taken.
    fn asked(&self) -> Vec<Document> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
}

/// How the single-transaction path answered.
fn direct(outcome: Result<DirectPersonalCommandOutcome, CommandLedgerError>) -> String {
    match outcome {
        Ok(DirectPersonalCommandOutcome::Committed(_)) => "committed".into(),
        Ok(DirectPersonalCommandOutcome::Fallback) => "fallback".into(),
        Ok(DirectPersonalCommandOutcome::AccountDeletionInProgress) => "account deletion".into(),
        Err(error) => format!("{error:?}"),
    }
}

/// The owner's ready Agent, shared with a Guild workspace through the
/// owner's own interfaces, under a grant nothing has started on yet.
struct World {
    client: Client,
    name: String,
    database: Database,
    agent: Agent,
    parent: Sandbox,
    owner: Caller,
    shares: Arc<GuildShareService>,
    grants: GuildLaunchGrantService,
    share: GuildShare,
    grant: GuildLaunchGrant,
    policy: GuildLaunchPolicy,
    process: Process,
    /// Where every process of this world passes on what its runtime is sent.
    input: Option<ConversationInputSender>,
}

impl World {
    async fn new(prefix: &str, policy: GuildLaunchPolicy) -> Self {
        Self::with_capabilities(prefix, policy, &[]).await
    }

    async fn with_capabilities(
        prefix: &str,
        policy: GuildLaunchPolicy,
        controls: &[RuntimeCapability],
    ) -> Self {
        Self::heard(prefix, policy, controls, None).await
    }

    async fn heard(
        prefix: &str,
        policy: GuildLaunchPolicy,
        controls: &[RuntimeCapability],
        input: Option<ConversationInputSender>,
    ) -> Self {
        Self::heard_in(prefix, policy, controls, input, WORKSPACE).await
    }

    /// The same, with the Agent shared with `workspace`.
    async fn heard_in(
        prefix: &str,
        policy: GuildLaunchPolicy,
        controls: &[RuntimeCapability],
        input: Option<ConversationInputSender>,
        workspace: &str,
    ) -> Self {
        let (client, name) = database(prefix).await;
        let (seeded, mut agent, parent, _, _, _) = composed(&client, &name).await;
        if !controls.is_empty() {
            agent.capabilities = RuntimeCapabilities::new(
                [RuntimeCapability::Conversation]
                    .into_iter()
                    .chain(controls.iter().copied()),
            );
            seeded
                .agents
                .replace_one(
                    doc! {"_id": agent.id.as_str()},
                    crate::store::agents::agent_document(&agent).unwrap(),
                )
                .await
                .unwrap();
        }
        let database = client.database(&name);
        crate::store::prepare_guild_shares_for_test(&database).await;
        crate::store::prepare_guild_launch_for_test(&database).await;
        crate::store::prepare_guild_launch_marks_for_test(&database).await;
        let process = Process::heard(&client, &name, &agent, policy, input.clone()).await;
        let owner = Caller::new(
            agent.owner.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        );
        let shares = shares(&process.store);
        let (share, created) = shares.create(&owner, &agent.id, workspace).await.unwrap();
        assert!(created);
        let grants = GuildLaunchGrantService::new(
            shares.clone(),
            Arc::new(process.store.guild_launch_grants()),
            Arc::new(process.store.guild_launch_uses()),
            Arc::new(AvailableAccounts),
            // Asked when the grant is given. The process's own source is
            // the one asked about runs, and tests count its questions.
            Arc::new(KnownAccounts::default()),
            policy,
        );
        let request = GuildLaunchGrantRequest {
            expected_version: share.mapping_version,
            access: "owner".into(),
            expires_at: at(3600),
        };
        let (view, created) = grants
            .grant(&owner, &share.share_id, &request, "grant-key")
            .await
            .unwrap();
        assert!(created);
        Self {
            client,
            name,
            database,
            agent,
            parent,
            owner,
            shares,
            grants,
            share,
            grant: view.grant,
            policy,
            process,
            input,
        }
    }

    /// Another process over the same records, as after a restart.
    async fn restarted(&self, policy: GuildLaunchPolicy) -> Process {
        let input = self.input.clone();
        Process::heard(&self.client, &self.name, &self.agent, policy, input).await
    }

    async fn admit(&self, key: &str) -> Result<GuildLaunchUse, GuildLaunchStartError> {
        self.process
            .launches
            .admit_run(&self.share.share_id, WORKSPACE, key, TASK)
            .await
    }

    async fn command(&self, record: &GuildLaunchUse) -> AdmittedAgentCommand {
        self.process
            .store
            .get_command(record.command_id.as_ref().unwrap())
            .await
            .unwrap()
            .unwrap()
    }

    async fn commands(&self) -> u64 {
        self.process
            .store
            .agent_commands
            .count_documents(doc! {})
            .await
            .unwrap()
    }

    async fn row(&self, collection: &str, id: &str) -> Document {
        self.database
            .collection::<Document>(collection)
            .find_one(doc! {"_id": id})
            .await
            .unwrap()
            .unwrap()
    }

    async fn grant_row(&self) -> Document {
        self.row(GRANTS, self.grant.grant_id.as_str()).await
    }

    /// Starts counted under the grant: in all, and in its current day.
    async fn counted(&self) -> (i64, i64) {
        let row = self.grant_row().await;
        (
            row.get_i64("used_total").unwrap(),
            row.get_i64("used_today").unwrap(),
        )
    }

    async fn use_rows(&self) -> Vec<Document> {
        use futures_util::TryStreamExt;
        self.database
            .collection::<Document>(USES)
            .find(doc! {"share_id": self.share.share_id.as_str()})
            .sort(doc! {"admitted_at": 1, "_id": 1})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap()
    }

    /// Writes straight into a record, past every service: the state a
    /// correct writer never leaves, or one the clock alone brings about.
    async fn write(&self, collection: &str, id: &str, update: Document) {
        let written = self
            .database
            .collection::<Document>(collection)
            .update_one(doc! {"_id": id}, update)
            .await
            .unwrap();
        assert_eq!(written.matched_count, 1);
    }

    async fn write_grant(&self, set: Document) {
        self.write(GRANTS, self.grant.grant_id.as_str(), doc! {"$set": set})
            .await;
    }

    async fn agent_now(&self) -> Agent {
        self.process
            .store
            .get_agent(&self.agent.id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn parent_now(&self) -> Sandbox {
        self.process
            .store
            .get_sandbox(&self.parent.id)
            .await
            .unwrap()
            .unwrap()
    }

    /// A command of the owner's own, built against the records as they stand.
    async fn owner_request(&self, key: &str, command: AgentCommand) -> CommandReservation {
        let mut request = live_request(&self.agent_now().await, &self.parent_now().await, key);
        if !matches!(command, AgentCommand::Message { .. }) {
            request.response_id = None;
        }
        request.envelope.request_fingerprint = command.fingerprint().unwrap();
        request.envelope.command = command;
        request
    }

    /// The reservation the grant's own admission makes for `key`.
    async fn launch_request(&self, key: &str) -> (CommandReservation, GuildLaunchAdmission) {
        let mut request = self.owner_request(key, AgentCommand::message(TASK)).await;
        request.envelope.actor = AgentActor::Api {
            subject: self.agent.owner.clone(),
            delegation_id: None,
        };
        request.envelope.source.kind = AgentSourceKind::Api;
        request.envelope.authorization = self.grant.command_authority();
        let stored = self
            .process
            .store
            .guild_launch_grants()
            .get(&self.grant.grant_id)
            .await
            .unwrap()
            .unwrap();
        let admission = GuildLaunchAdmission {
            grant: stored,
            use_id: GuildLaunchUseId::generate(),
            use_key: key.into(),
        };
        (request, admission)
    }

    /// The owner's own command as the single-transaction path takes it,
    /// with room in the queue for it.
    async fn direct_request(
        &self,
        key: &str,
        command: AgentCommand,
    ) -> DirectPersonalCommandRequest {
        let request = self.owner_request(key, command).await;
        let confirmed: DirectAuthorityConfirmation =
            Box::pin(async { Ok::<bool, CommandAuthorizationError>(true) });
        DirectPersonalCommandRequest {
            caller: self.owner.clone(),
            actor: request.envelope.actor,
            source_kind: request.envelope.source.kind,
            agent_id: self.agent.id.clone(),
            command: request.envelope.command,
            command_id: request.envelope.command_id,
            response_id: request.response_id,
            request_fingerprint: request.envelope.request_fingerprint,
            authorization: request.envelope.authorization,
            key_sha256: request.key_sha256,
            admitted_at: request.admitted_at,
            queue_deadline: request.queue_deadline,
            queue_capacity: MAX_COMMAND_QUEUE_CAPACITY,
            authority_deadline: None,
            claim: layer2_core::OperationClaim::new(
                self.agent.owner.clone(),
                "agent-command",
                key,
                [7; 32],
                SystemTime::now() + Duration::from_secs(60),
                Duration::from_secs(60),
            ),
            outcome: Vec::new(),
            confirm_authority: Mutex::new(Some(confirmed)),
            authority_is_current: Box::new(|| true),
        }
    }

    /// Leaves three unfinished commands of this Agent that cannot be read
    /// back and that Guild had no part in beginning `turn` with: one still
    /// waiting, one that began `turn` under an authority that only looks
    /// like a grant's, and one a grant's command left at another turn.
    async fn unreadable_commands(&self, turn: u64) {
        use crate::store::agent_commands::records;
        use futures_util::TryStreamExt;
        let turn = i64::try_from(turn).unwrap();
        let row = |name: &str, status: &str, order: i64, record: Document| {
            doc! {
                "_id": format!("cmd_unreadable_{name}"),
                "agent_id": self.agent.id.as_str(),
                "status": status,
                "scope": format!("unreadable:{name}"),
                "key_sha256": name,
                "agent_order": order,
                "record": record,
            }
        };
        let began = |authority: &str, turn: i64| {
            doc! {
                "receipt": {"envelope": {"authorization": {"authority_id": authority}}},
                "work": {"dispatch": {"turn_sequence": turn}},
            }
        };
        let granted = self.grant.command_authority().authority_id;
        let commands = &self.process.store.agent_commands;
        commands
            .insert_many([
                row("waiting", "queued", 9_000_001, doc! {}),
                row(
                    "lookalike",
                    "running",
                    9_000_002,
                    began(&format!("personal:{granted}"), turn),
                ),
                row(
                    "elsewhere",
                    "running",
                    9_000_003,
                    began(&granted, turn + 1_000),
                ),
            ])
            .await
            .unwrap();
        // Each is among the Agent's unfinished commands, and none reads.
        let unfinished: Vec<Document> = commands
            .find(doc! {
                "agent_id": self.agent.id.as_str(),
                "status": {"$in": records::UNFINISHED},
            })
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        let unreadable = unfinished
            .iter()
            .filter(|row| records::read(row).is_err())
            .count();
        assert_eq!(unreadable, 3);
    }

    /// Nothing began: no input reached the runtime, the Agent is as it
    /// was, the command still waits undispatched, and nothing was counted.
    async fn nothing_started(&self, record: &GuildLaunchUse, counted: (i64, i64), agent: &Agent) {
        assert_eq!(self.process.sent(), 0);
        assert_eq!(self.counted().await, counted);
        assert_eq!(&self.agent_now().await, agent);
        let command = self.command(record).await;
        assert_eq!(command.work.dispatch, None);
        let rows = self.use_rows().await;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].get_str("state").unwrap(), "admitted");
        assert!(!rows[0].contains_key("turn_sequence"));
    }

    async fn discard(self) {
        self.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn one_run_key_takes_one_start_counted_where_its_turn_begins() {
    let world = World::new("guild_launch_start", limits(5, 20)).await;
    // The owner's own sign-in is gone. Nothing a launch does depends on it.
    *world.process.personal.0.lock().unwrap() = Err(CommandAuthorizationError::Revoked);

    let (first, second) = tokio::join!(world.admit("run-1"), world.admit("run-1"));
    let admitted = first.unwrap();
    assert_eq!(second.unwrap(), admitted);
    assert_eq!(admitted.state, GuildLaunchUseState::Admitted);
    assert_eq!(admitted.grant_id.as_ref(), Some(&world.grant.grant_id));
    assert_eq!(admitted.agent_id, world.agent.id);
    let command = world.command(&admitted).await;
    assert_eq!(command.status, AgentResponseStatus::Queued);
    assert_eq!(
        command.receipt.envelope.authorization.authority_id,
        format!("guild-launch:{}", world.grant.grant_id)
    );
    assert!(world.grant.admits(&command.receipt.envelope));
    // Nothing is running, so it waits no longer than any command would.
    assert_eq!(may_wait(&command), 300);

    // The key has its answer: the same record again, and no second command.
    assert_eq!(world.admit("run-1").await, Ok(admitted.clone()));
    assert_eq!(
        world
            .process
            .launches
            .admit_run(&world.share.share_id, WORKSPACE, "run-1", "Another task.")
            .await,
        Err(GuildLaunchStartError::KeyConflict)
    );
    assert_eq!(world.commands().await, 1);
    // Waiting counts nothing.
    assert_eq!(world.counted().await, (0, 0));

    world.process.work("replica-one", &command).await;
    assert_eq!(world.process.sent(), 1);
    let turn = world.agent_now().await.conversation.active_turn.unwrap();
    let dispatched = world.command(&admitted).await;
    assert_eq!(dispatched.status, AgentResponseStatus::InProgress);
    assert_eq!(
        dispatched.work.dispatch.as_ref().unwrap().turn_sequence,
        turn
    );
    let started = world.admit("run-1").await.unwrap();
    assert_eq!(started.state, GuildLaunchUseState::Started);
    assert_eq!(started.turn_sequence, Some(turn));
    assert_eq!(started.use_id, admitted.use_id);
    assert_eq!(world.counted().await, (1, 1));
    let grant = world.grant_row().await;
    assert_eq!(grant.get_str("usage_day").unwrap(), day(0));
    assert_eq!(grant.get_str("state").unwrap(), "active");

    // Another worker, after a restart, begins nothing and counts nothing.
    let replica = world.restarted(world.policy).await;
    replica.work("replica-two", &dispatched).await;
    assert_eq!((world.process.sent(), replica.sent()), (1, 0));
    assert_eq!(world.counted().await, (1, 1));
    assert_eq!(world.admit("run-1").await, Ok(started));
    assert_eq!(world.commands().await, 1);

    // Both decisions are recorded under the grant, and the use record
    // holds neither the task nor any credential.
    let audits = world
        .process
        .store
        .command_authorization_audits(
            &command.receipt.envelope.command_id,
            &PageRequest::new(20, None).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(audits.items.len(), 2);
    for audit in &audits.items {
        assert_eq!(audit.credential_authority, world.grant.command_authority());
    }
    let rows = world.use_rows().await;
    assert_eq!(rows.len(), 1);
    let mut fields: Vec<_> = rows[0].keys().map(String::as_str).collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        [
            "_id",
            "admitted_at",
            "agent_id",
            "command_id",
            "document_schema_version",
            "grant_id",
            "open",
            "owner",
            "response_id",
            "share_id",
            "started_at",
            "state",
            "turn_sequence",
            "use_key",
        ]
    );
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_dispatch_refuses_and_counts_nothing_once_the_share_moved_on_under_a_grant_that_still_reads_active(
) {
    let world = World::new("guild_launch_moved", limits(5, 20)).await;
    let admitted = world.admit("run-1").await.unwrap();
    let agent = world.agent_now().await;
    // A worker has claimed the command and judged it, with everything in order.
    let (claimed, authority) = world.process.judged(&agent).await;
    let agent = world.agent_now().await;

    // First the records: the share stands at a later version, and the grant
    // was not ended with it. No correct writer leaves them so.
    world
        .write(
            SHARES,
            world.share.share_id.as_str(),
            doc! {"$inc": {"mapping_version": 1_i64}},
        )
        .await;
    let share = world.row(SHARES, world.share.share_id.as_str()).await;
    let grant = world.grant_row().await;
    assert_eq!(share.get_i64("mapping_version").unwrap(), 2);
    assert_eq!(share.get_str("state").unwrap(), "active");
    assert_eq!(grant.get_i64("mapping_version").unwrap(), 1);
    assert_eq!(grant.get_str("state").unwrap(), "active");
    assert!(!grant.contains_key("end"));

    // The dispatch transaction reads the share and the grant itself.
    assert_eq!(
        world
            .process
            .execution
            .execute_with_authority(&claimed, Some(authority))
            .await,
        CommandAttempt::Retry
    );
    world.nothing_started(&admitted, (0, 0), &agent).await;
    assert_eq!(world.grant_row().await, grant);

    // The worker gives the command back, as after any attempt that began
    // nothing. Judged again from the records, it is refused for good.
    let claim = &claimed.work.lease.as_ref().unwrap().claim;
    world
        .process
        .store
        .release_command_claim(claim, layer2_core::now_rfc3339())
        .await
        .unwrap();
    let replica = world.restarted(world.policy).await;
    replica.work("replica-two", &claimed).await;
    let refused = world.command(&admitted).await;
    assert_eq!(refused.status, AgentResponseStatus::Failed);
    assert_eq!(
        refused.work.failure.unwrap().code,
        CommandFailureCode::AuthorityRevoked
    );
    assert_eq!((world.process.sent(), replica.sent()), (0, 0));
    assert_eq!(world.counted().await, (0, 0));
    assert_eq!(world.agent_now().await.conversation.active_turn, None);

    // The key keeps that answer, and a new key finds no grant to take it.
    let answer = world.admit("run-1").await.unwrap();
    assert_eq!(answer.state, GuildLaunchUseState::Refused);
    assert_eq!(answer.refusal.as_deref(), Some("authority_revoked"));
    assert_eq!(answer.turn_sequence, None);
    let other = world.admit("run-2").await.unwrap();
    assert_eq!(other.refusal.as_deref(), Some(refusal::GRANT_MISMATCH));
    assert_eq!(world.commands().await, 1);
    assert_eq!(world.counted().await, (0, 0));
    world.discard().await;
}

/// What can happen after a worker judged a waiting command and before the
/// transaction that begins its turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Meanwhile {
    Nothing,
    OwnerRevoked,
    ShareCancelled,
    Expired,
    TotalUsedUp,
    TodayUsedUp,
    LimitsUnconfigured,
    OwnerErasing,
    PreviousAgentWorking,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_judged_command_begins_no_turn_once_its_grant_cannot_take_the_start() {
    for meanwhile in [
        Meanwhile::Nothing,
        Meanwhile::OwnerRevoked,
        Meanwhile::ShareCancelled,
        Meanwhile::Expired,
        Meanwhile::TotalUsedUp,
        Meanwhile::TodayUsedUp,
        Meanwhile::LimitsUnconfigured,
        Meanwhile::OwnerErasing,
        Meanwhile::PreviousAgentWorking,
    ] {
        let world = World::new("guild_launch_gate", limits(5, 20)).await;
        let admitted = world.admit("run-1").await.unwrap();
        let (claimed, authority) = world.process.judged(&world.agent_now().await).await;
        let agent = world.agent_now().await;
        let mut execution = world.process.execution.clone();
        let mut counted = (0, 0);
        match meanwhile {
            Meanwhile::Nothing => {}
            Meanwhile::OwnerRevoked => {
                world
                    .grants
                    .revoke(&world.owner, &world.share.share_id, &world.grant.grant_id)
                    .await
                    .unwrap();
            }
            Meanwhile::ShareCancelled => {
                world
                    .shares
                    .cancel(&world.owner, &world.share.share_id, 1)
                    .await
                    .unwrap();
            }
            // Only the database clock ends this one: it still reads active.
            Meanwhile::Expired => {
                world
                    .write_grant(doc! {"granted_at": at(-7200), "expires_at": at(-1)})
                    .await;
            }
            Meanwhile::TotalUsedUp => {
                counted = (20, 0);
                world.write_grant(doc! {"used_total": 20_i64}).await;
            }
            Meanwhile::TodayUsedUp => {
                counted = (5, 5);
                world
                    .write_grant(
                        doc! {"used_total": 5_i64, "used_today": 5_i64, "usage_day": day(0)},
                    )
                    .await;
            }
            // The start is taken against the limits of the process taking it.
            Meanwhile::LimitsUnconfigured => {
                let unconfigured = GuildLaunchPolicy {
                    total_limit: None,
                    ..world.policy
                };
                execution = world.restarted(unconfigured).await.execution;
            }
            Meanwhile::OwnerErasing => {
                MongoAccountDeletionStore::open(&world.database)
                    .await
                    .unwrap()
                    .request(&world.agent.owner, "erase-owner", &at(0))
                    .await
                    .unwrap();
            }
            // The share replaced another Agent whose work is not finished.
            Meanwhile::PreviousAgentWorking => {
                let mut previous = ready_agent(&world.parent, "agt_previous");
                previous.status = AgentStatus::Working;
                insert_agent(&world.process.store, &previous, &at(0)).await;
                world
                    .write(
                        SHARES,
                        world.share.share_id.as_str(),
                        doc! {"$set": {"agent_lineage": [previous.id.as_str(), world.agent.id.as_str()]}},
                    )
                    .await;
            }
        }
        let grant = world.grant_row().await;
        let attempt = execution
            .execute_with_authority(&claimed, Some(authority))
            .await;
        if meanwhile == Meanwhile::Nothing {
            assert_eq!(attempt, CommandAttempt::Finished);
            assert_eq!(world.process.sent(), 1);
            assert_eq!(world.counted().await, (1, 1));
            assert_eq!(
                world.use_rows().await[0].get_str("state").unwrap(),
                "started"
            );
        } else {
            // The authority judged before the change was still in hand, so
            // this refusal is the dispatch transaction's own.
            assert_eq!(attempt, CommandAttempt::Retry, "{meanwhile:?}");
            world.nothing_started(&admitted, counted, &agent).await;
            assert_eq!(world.grant_row().await, grant, "{meanwhile:?}");
        }
        world.discard().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_waiting_command_is_refused_for_good_after_its_grant_ended() {
    for (ended, next_key) in [
        (Meanwhile::OwnerRevoked, refusal::NOT_GRANTED),
        (Meanwhile::ShareCancelled, refusal::SHARE_NOT_ACTIVE),
        (Meanwhile::Expired, refusal::GRANT_EXPIRED),
    ] {
        let world = World::new("guild_launch_ended", limits(5, 20)).await;
        let admitted = world.admit("run-1").await.unwrap();
        let command = world.command(&admitted).await;
        match ended {
            Meanwhile::OwnerRevoked => {
                world
                    .grants
                    .revoke(&world.owner, &world.share.share_id, &world.grant.grant_id)
                    .await
                    .unwrap();
            }
            Meanwhile::ShareCancelled => {
                world
                    .shares
                    .cancel(&world.owner, &world.share.share_id, 1)
                    .await
                    .unwrap();
            }
            _ => {
                world
                    .write_grant(doc! {"granted_at": at(-7200), "expires_at": at(-1)})
                    .await;
            }
        }
        // The process that admitted it is gone. Another one finds the
        // command in the queue and judges it from the records alone.
        let replica = world.restarted(world.policy).await;
        assert_eq!(
            replica.execution.check_queued(&command).await,
            CommandReadiness::Reject(CommandFailureCode::AuthorityRevoked),
            "{ended:?}"
        );
        replica.work("replica-two", &command).await;
        let refused = world.command(&admitted).await;
        assert_eq!(refused.status, AgentResponseStatus::Failed, "{ended:?}");
        assert_eq!(
            refused.work.failure.unwrap().code,
            CommandFailureCode::AuthorityRevoked
        );
        assert_eq!(refused.work.dispatch, None);
        assert_eq!((world.process.sent(), replica.sent()), (0, 0));
        assert_eq!(world.counted().await, (0, 0));
        assert_eq!(world.agent_now().await.conversation.active_turn, None);

        let answer = world.admit("run-1").await.unwrap();
        assert_eq!(answer.state, GuildLaunchUseState::Refused, "{ended:?}");
        assert_eq!(answer.refusal.as_deref(), Some("authority_revoked"));
        let other = world.admit("run-2").await.unwrap();
        assert_eq!(other.refusal.as_deref(), Some(next_key), "{ended:?}");
        assert_eq!(world.commands().await, 1);
        assert_eq!(world.use_rows().await.len(), 2);
        world.discard().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_launch_admitted_under_a_running_turn_may_wait_half_an_hour_but_never_past_its_grant() {
    for expires in [false, true] {
        let world = World::new("guild_launch_long_wait", limits(5, 20)).await;
        let store = &world.process.store;
        // The owner's own turn is running when the launch arrives.
        let own = record(
            store
                .reserve_command(
                    world
                        .owner_request("own-message", AgentCommand::message("Mine."))
                        .await,
                )
                .await
                .unwrap(),
        );
        world.process.work("replica-one", &own).await;
        assert_eq!(world.process.sent(), 1);
        let busy = world.agent_now().await;
        assert_eq!(busy.status, AgentStatus::Working);
        let running = busy.conversation.active_turn.unwrap();

        // It may wait for that turn as long as the owner's own follow-up
        // may: half an hour, where a quiet Agent allows five minutes.
        let admitted = world.admit("run-1").await.unwrap();
        let command = world.command(&admitted).await;
        assert_eq!(may_wait(&command), 1_800);
        assert_eq!(
            world.process.execution.check_queued(&command).await,
            CommandReadiness::WaitingForActiveTurn
        );
        assert_eq!(world.counted().await, (0, 0));

        if expires {
            // The grant runs out while the command waits. Its place in the
            // queue is good for most of the half hour still.
            world
                .write_grant(doc! {"granted_at": at(-7200), "expires_at": at(-1)})
                .await;
            assert!(!command.queue_expired(&at(1_700)));
        }
        // The owner's turn ends as the runtime reports it.
        DurableAgentUpdateRecorder::new(store.clone())
            .record_update(
                &world.agent.id,
                busy.conversation.runtime_generation.unwrap(),
                &mut AgentMessageAssembly::default(),
                &ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
                layer2_core::now_rfc3339(),
            )
            .await
            .unwrap();
        assert_eq!(
            store
                .reconcile_command(&own.receipt.envelope.command_id)
                .await
                .unwrap()
                .status,
            AgentResponseStatus::Completed
        );
        assert_eq!(world.agent_now().await.conversation.active_turn, None);

        // Another process finds the command next in the queue and judges
        // it from the records alone.
        let replica = world.restarted(world.policy).await;
        replica.work("replica-two", &command).await;
        let after = world.command(&admitted).await;
        let answer = world.admit("run-1").await.unwrap();
        if expires {
            assert_eq!(after.status, AgentResponseStatus::Failed);
            assert_eq!(
                after.work.failure.unwrap().code,
                CommandFailureCode::AuthorityRevoked
            );
            assert_eq!(after.work.dispatch, None);
            assert_eq!((world.process.sent(), replica.sent()), (1, 0));
            assert_eq!(world.counted().await, (0, 0));
            assert_eq!(world.agent_now().await.conversation.active_turn, None);
            assert_eq!(answer.state, GuildLaunchUseState::Refused);
            assert_eq!(answer.refusal.as_deref(), Some("authority_revoked"));
        } else {
            // A turn of its own, counted where it begins.
            assert_eq!((world.process.sent(), replica.sent()), (1, 1));
            let turn = world.agent_now().await.conversation.active_turn.unwrap();
            assert_ne!(turn, running);
            assert_eq!(after.work.dispatch.unwrap().turn_sequence, turn);
            assert_eq!(answer.state, GuildLaunchUseState::Started);
            assert_eq!(answer.turn_sequence, Some(turn));
            assert_eq!(world.counted().await, (1, 1));
        }
        world.discard().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_new_grant_does_not_start_what_waited_under_the_old_one() {
    let world = World::new("guild_launch_regrant", limits(5, 20)).await;
    let admitted = world.admit("run-1").await.unwrap();
    let command = world.command(&admitted).await;
    world
        .grants
        .revoke(&world.owner, &world.share.share_id, &world.grant.grant_id)
        .await
        .unwrap();
    // The owner decides again: a new grant on the same share.
    let request = GuildLaunchGrantRequest {
        expected_version: world.share.mapping_version,
        access: "owner".into(),
        expires_at: at(3600),
    };
    let (again, created) = world
        .grants
        .grant(&world.owner, &world.share.share_id, &request, "grant-key-2")
        .await
        .unwrap();
    assert!(created);
    let again = again.grant.grant_id;
    assert_ne!(again, world.grant.grant_id);

    // While the old command waits, it still holds the share.
    assert_eq!(world.admit("run-2").await, Err(GuildLaunchStartError::Busy));
    // It is judged by the grant it was admitted under, which has ended.
    let replica = world.restarted(world.policy).await;
    replica.work("replica-two", &command).await;
    let refused = world.command(&admitted).await;
    assert_eq!(refused.status, AgentResponseStatus::Failed);
    assert_eq!(
        refused.work.failure.unwrap().code,
        CommandFailureCode::AuthorityRevoked
    );
    assert_eq!(refused.work.dispatch, None);
    assert_eq!((world.process.sent(), replica.sent()), (0, 0));

    // Its key keeps that answer. A new key starts under the new grant, and
    // is counted there alone.
    let answer = world.admit("run-1").await.unwrap();
    assert_eq!(answer.state, GuildLaunchUseState::Refused);
    assert_eq!(answer.refusal.as_deref(), Some("authority_revoked"));
    assert_eq!(answer.grant_id.as_ref(), Some(&world.grant.grant_id));
    assert_eq!(world.commands().await, 1);
    let next = world.admit("run-2").await.unwrap();
    assert_eq!(next.state, GuildLaunchUseState::Admitted);
    assert_eq!(next.grant_id.as_ref(), Some(&again));
    world
        .process
        .work("replica-one", &world.command(&next).await)
        .await;
    assert_eq!(world.process.sent(), 1);
    assert_eq!(world.counted().await, (0, 0));
    let counted = world.row(GRANTS, again.as_str()).await;
    assert_eq!(counted.get_i64("used_total").unwrap(), 1);
    assert_eq!(counted.get_i64("used_today").unwrap(), 1);
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn starts_are_counted_by_utc_day_on_the_database_clock() {
    let world = World::new("guild_launch_day", limits(5, 20)).await;
    // Yesterday's starts were used up. Today is a new day.
    world
        .write_grant(doc! {"used_total": 5_i64, "used_today": 5_i64, "usage_day": day(-86_400)})
        .await;
    let admitted = world.admit("run-1").await.unwrap();
    assert_eq!(admitted.state, GuildLaunchUseState::Admitted);
    world
        .process
        .work("replica-one", &world.command(&admitted).await)
        .await;
    assert_eq!(world.process.sent(), 1);
    assert_eq!(world.counted().await, (6, 1));
    assert_eq!(
        world.grant_row().await.get_str("usage_day").unwrap(),
        day(0)
    );
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_grant_at_a_limit_starts_nothing_and_counts_nothing() {
    let world = World::new("guild_launch_limits", limits(5, 20)).await;
    let unchanged = |row: &Document| {
        (
            row.get_str("state").unwrap().to_owned(),
            row.contains_key("end"),
            row.get_i64("admission_fence").unwrap(),
        )
    };

    // Today's starts are used up: nothing is recorded, and the key may be
    // presented again from the next 00:00 UTC.
    world
        .write_grant(doc! {"used_total": 5_i64, "used_today": 5_i64, "usage_day": day(0)})
        .await;
    assert_eq!(
        world.admit("run-1").await,
        Err(GuildLaunchStartError::DailyLimitReached {
            retry_at: format!("{}T00:00:00Z", day(86_400))
        })
    );
    assert_eq!(world.use_rows().await, vec![]);
    assert_eq!(world.counted().await, (5, 5));

    // The total is used up: refused for good. Ending the grant is not this
    // change's work, so it still reads active.
    world
        .write_grant(doc! {"used_total": 20_i64, "used_today": 0_i64})
        .await;
    let refused = world.admit("run-2").await.unwrap();
    assert_eq!(refused.state, GuildLaunchUseState::Refused);
    assert_eq!(
        refused.refusal.as_deref(),
        Some(refusal::TOTAL_LIMIT_REACHED)
    );
    assert_eq!(world.admit("run-2").await, Ok(refused));
    assert_eq!(world.counted().await, (20, 0));
    assert_eq!(
        unchanged(&world.grant_row().await),
        ("active".into(), false, 0)
    );
    assert_eq!(world.commands().await, 0);

    // The last start is taken like any other, and no other follows it.
    world.write_grant(doc! {"used_total": 19_i64}).await;
    let last = world.admit("run-3").await.unwrap();
    world
        .process
        .work("replica-one", &world.command(&last).await)
        .await;
    assert_eq!(world.process.sent(), 1);
    assert_eq!(world.counted().await, (20, 1));
    assert_eq!(
        unchanged(&world.grant_row().await),
        ("active".into(), false, 1)
    );
    let after = world.admit("run-4").await.unwrap();
    assert_eq!(after.refusal.as_deref(), Some(refusal::TOTAL_LIMIT_REACHED));
    assert_eq!(world.commands().await, 1);
    assert_eq!(world.counted().await, (20, 1));
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_share_holds_one_launch_until_it_settles() {
    let world = World::new("guild_launch_one", limits(5, 20)).await;
    let (a, b) = tokio::join!(world.admit("run-a"), world.admit("run-b"));
    // The one that lost the race recorded nothing. It was told to come
    // back: the share is held, or the Agent could not take it just then.
    use GuildLaunchStartError::{AgentUnavailable, Busy};
    let (held, waiting_key) = match (a, b) {
        (Ok(held), Err(Busy | AgentUnavailable)) => (held, "run-b"),
        (Err(Busy | AgentUnavailable), Ok(held)) => (held, "run-a"),
        other => panic!("one launch holds the share, got {other:?}"),
    };
    assert_eq!(held.state, GuildLaunchUseState::Admitted);
    assert_eq!(world.commands().await, 1);
    assert_eq!(world.use_rows().await.len(), 1);
    assert_eq!(world.admit(waiting_key).await, Err(Busy));

    // The waiting command is refused without starting, as when its Agent
    // was stopped. The share is free again and the old key keeps its answer.
    let command = world.command(&held).await;
    world
        .process
        .store
        .reject_unclaimed_command(
            &command.receipt.envelope.command_id,
            command.revision,
            CommandFailureCode::AgentUnavailable,
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    let next = world.admit(waiting_key).await.unwrap();
    assert_eq!(next.state, GuildLaunchUseState::Admitted);
    assert_ne!(next.command_id, held.command_id);
    let settled = world.admit(&held.use_key).await.unwrap();
    assert_eq!(settled.state, GuildLaunchUseState::Refused);
    assert_eq!(settled.refusal.as_deref(), Some("agent_unavailable"));
    assert_eq!(world.commands().await, 2);
    assert_eq!(world.counted().await, (0, 0));
    assert_eq!(
        world.grant_row().await.get_i64("admission_fence").unwrap(),
        2
    );
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_grants_authority_is_reserved_only_by_its_own_admission() {
    let world = World::new("guild_launch_reserve", limits(5, 20)).await;
    let store = &world.process.store;
    let nothing_written = || async {
        assert_eq!(world.commands().await, 0);
        assert_eq!(world.use_rows().await, vec![]);
        assert_eq!(
            world.grant_row().await.get_i64("admission_fence").unwrap(),
            0
        );
    };

    // No other admission path carries a grant's authority.
    let (request, admission) = world.launch_request("run-1").await;
    assert!(admission.admitted(&request).is_some());
    assert_eq!(
        store.reserve_command(request.clone()).await,
        Err(CommandLedgerError::NotAdmissible)
    );
    assert_eq!(
        store
            .reserve_command_at_sandbox_fence(request.clone(), 0)
            .await,
        Err(CommandLedgerError::NotAdmissible)
    );
    // The grant's admission carries nothing else.
    let plain = world
        .owner_request("run-1", AgentCommand::message(TASK))
        .await;
    assert_eq!(
        store.reserve_guild_launch(plain, &admission).await,
        Err(CommandLedgerError::NotAdmissible)
    );
    let steer = AgentCommand::Steer {
        input: AgentInput::text(TASK),
    };
    let mut shaped = request.clone();
    shaped.envelope.request_fingerprint = steer.fingerprint().unwrap();
    shaped.envelope.command = steer;
    assert_eq!(
        store.reserve_guild_launch(shaped, &admission).await,
        Err(CommandLedgerError::NotAdmissible)
    );
    // A grant that is not the stored one, in any field, admits nothing.
    let mut stale = admission.clone();
    stale.grant.used_total += 1;
    stale.grant.used_today += 1;
    assert_eq!(
        store.reserve_guild_launch(request.clone(), &stale).await,
        Err(CommandLedgerError::NotAdmissible)
    );
    nothing_written().await;

    let reserved = record(
        store
            .reserve_guild_launch(request.clone(), &admission)
            .await
            .unwrap(),
    );
    assert_eq!(
        world.grant_row().await.get_i64("admission_fence").unwrap(),
        1
    );
    assert_eq!(world.use_rows().await.len(), 1);
    // The same reservation again is the same command, and one use.
    assert_eq!(
        record(
            store
                .reserve_guild_launch(request, &admission)
                .await
                .unwrap()
        ),
        reserved
    );
    assert_eq!(world.commands().await, 1);
    assert_eq!(world.use_rows().await.len(), 1);

    // It begins no turn without an authority judged for it.
    let agent = world.agent_now().await;
    let claimed = store
        .claim_next_command(claim_request(
            &agent,
            "unjudged-worker",
            &layer2_core::now_rfc3339(),
        ))
        .await
        .unwrap()
        .unwrap();
    let claim = &claimed.work.lease.as_ref().unwrap().claim;
    let agent = world.agent_now().await;
    assert_eq!(
        store
            .commit_agent_conversation(super::super::work_tests::message_mutation(
                &agent,
                &world.parent_now().await,
                claim
            ))
            .await
            .map(|_| ()),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(world.counted().await, (0, 0));
    assert_eq!(world.agent_now().await, agent);
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_owner_cannot_edit_or_cancel_what_guild_queued() {
    let world = World::new("guild_launch_queue", limits(5, 20)).await;
    let store = &world.process.store;
    let admitted = world.admit("run-1").await.unwrap();
    let guild = world.command(&admitted).await;
    let own = record(
        store
            .reserve_command(
                world
                    .owner_request("own-message", AgentCommand::message("Mine."))
                    .await,
            )
            .await
            .unwrap(),
    );
    // The owner's editable queue shows only the owner's own input.
    let listed = store.list_queued_inputs(&world.agent.id).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].receipt, own.receipt);

    let cancellation = |source: &AdmittedAgentCommand, key: &str, agent: Agent, parent: Sandbox| {
        let mut command = live_request(&agent, &parent, key);
        command.envelope.command = AgentCommand::Interrupt;
        command.envelope.request_fingerprint = command.envelope.command.fingerprint().unwrap();
        command.response_id = None;
        let mut audit = super::super::audit_tests::personal_audit(&agent, &parent);
        audit.capability = ResourceCapability::OperateAgent;
        audit.observations[0].capabilities = vec![audit.capability];
        command.admission_audit = Some(audit);
        QueuedCancellationReservation {
            command,
            target: QueuedCancellationTarget {
                response_id: source.receipt.response_id.clone().unwrap(),
                source_command_id: source.receipt.envelope.command_id.clone(),
                expected_command_revision: source.revision,
            },
            observed_agent: agent.into(),
        }
    };
    let (agent, parent) = (world.agent_now().await, world.parent_now().await);
    let edit = QueuedInputReservation {
        cancellation: cancellation(&guild, "edit-guild", agent.clone(), parent.clone()),
        text: "Do something else.".into(),
    };
    assert!(
        !matches!(
            store.edit_queued_input(edit).await,
            Ok(QueuedInputOutcome::Applied(_))
        ),
        "an edit of Guild's input was applied"
    );
    let cancel = cancellation(&guild, "cancel-guild", agent.clone(), parent.clone());
    assert!(
        !matches!(
            store.cancel_queued_response(cancel).await,
            Ok(QueuedCancellationOutcome::Applied(_))
        ),
        "Guild's input was cancelled"
    );
    // It waits exactly as it was admitted.
    assert_eq!(world.command(&admitted).await, guild);
    assert_eq!(
        world.use_rows().await[0].get_str("state").unwrap(),
        "admitted"
    );

    // The same requests against the owner's own input are applied.
    let (agent, parent) = (world.agent_now().await, world.parent_now().await);
    let cancel = cancellation(&own, "cancel-own", agent, parent);
    assert!(matches!(
        store.cancel_queued_response(cancel).await,
        Ok(QueuedCancellationOutcome::Applied(_))
    ));
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_turn_begun_for_guild_takes_no_more_input_but_can_be_interrupted() {
    let controls = [RuntimeCapability::Steer, RuntimeCapability::Interrupt];
    let steer = || AgentCommand::Steer {
        input: AgentInput::text("Do something else."),
    };

    // The owner's own turn takes the owner's further input.
    let own = World::with_capabilities("guild_launch_own_turn", limits(5, 20), &controls).await;
    let message = record(
        own.process
            .store
            .reserve_command(
                own.owner_request("own-message", AgentCommand::message("Mine."))
                    .await,
            )
            .await
            .unwrap(),
    );
    own.process.work("replica-one", &message).await;
    assert_eq!(own.process.sent(), 1);
    assert!(own.agent_now().await.conversation.active_turn.is_some());
    let steered = own
        .process
        .store
        .reserve_command(own.owner_request("steer-own", steer()).await)
        .await;
    assert!(
        matches!(steered, Ok(CommandReservationResult::Created(_))),
        "{steered:?}"
    );
    // A launch admitted meanwhile waits for its own turn: it adds nothing
    // to the owner's, and nothing is counted while it waits.
    let waiting = own.admit("run-1").await.unwrap();
    assert_eq!(
        own.process
            .execution
            .check_queued(&own.command(&waiting).await)
            .await,
        CommandReadiness::WaitingForActiveTurn
    );
    assert_eq!(own.process.sent(), 1);
    assert_eq!(own.counted().await, (0, 0));
    own.discard().await;

    let world = World::with_capabilities("guild_launch_turn", limits(5, 20), &controls).await;
    let store = &world.process.store;
    let admitted = world.admit("run-1").await.unwrap();
    world
        .process
        .work("replica-one", &world.command(&admitted).await)
        .await;
    assert_eq!(world.process.sent(), 1);
    let turn = world.agent_now().await.conversation.active_turn.unwrap();
    assert_eq!(
        world
            .command(&admitted)
            .await
            .work
            .dispatch
            .unwrap()
            .turn_sequence,
        turn
    );
    let before = world.commands().await;

    assert_eq!(
        store
            .reserve_command(world.owner_request("steer-guild", steer()).await)
            .await,
        Err(CommandLedgerError::NotAdmissible)
    );
    assert_eq!(world.commands().await, before);
    // The platform's own notice of changed service access still reaches
    // whatever turn is running.
    let notice = store
        .reserve_command_at_sandbox_fence(world.owner_request("access-notice", steer()).await, 0)
        .await;
    assert!(
        matches!(notice, Ok(CommandReservationResult::Created(_))),
        "{notice:?}"
    );
    // The owner can stop it.
    let interrupt = store
        .reserve_command(
            world
                .owner_request("interrupt-guild", AgentCommand::Interrupt)
                .await,
        )
        .await;
    assert!(
        matches!(interrupt, Ok(CommandReservationResult::Created(_))),
        "{interrupt:?}"
    );
    assert_eq!(world.agent_now().await.conversation.active_turn, Some(turn));
    assert_eq!(world.counted().await, (1, 1));

    // Commands nothing can read change neither answer: the refusal is the
    // same one, and the single-transaction path leaves it to the
    // reservation without writing anything.
    world.unreadable_commands(turn).await;
    let before = world.commands().await;
    let mut again = world.owner_request("steer-guild-again", steer()).await;
    again.queue_capacity = MAX_COMMAND_QUEUE_CAPACITY;
    assert_eq!(
        store.reserve_command(again).await,
        Err(CommandLedgerError::NotAdmissible)
    );
    assert_eq!(
        direct(
            store
                .reserve_direct_personal_command(
                    world.direct_request("steer-guild-direct", steer()).await
                )
                .await
        ),
        "fallback"
    );
    assert_eq!(world.commands().await, before);
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn an_owners_steer_is_decided_without_reading_any_command_back() {
    let controls = [RuntimeCapability::Steer, RuntimeCapability::Interrupt];
    let steer = || AgentCommand::Steer {
        input: AgentInput::text("Do something else."),
    };
    let roomy = |mut request: CommandReservation| {
        request.queue_capacity = MAX_COMMAND_QUEUE_CAPACITY;
        request
    };
    let world =
        World::with_capabilities("guild_launch_plain_steer", limits(5, 20), &controls).await;
    let message = record(
        world
            .process
            .store
            .reserve_command(
                world
                    .owner_request("own-message", AgentCommand::message("Mine."))
                    .await,
            )
            .await
            .unwrap(),
    );
    world.process.work("replica-one", &message).await;
    let turn = world.agent_now().await.conversation.active_turn.unwrap();
    // A launch waits for a turn of its own behind the owner's.
    world.admit("run-1").await.unwrap();

    // Only a Steer at a running turn asks whether Guild began that turn,
    // and it asks the database, once, for no more than the authority of
    // such a command if one is there. No command is read back.
    let watched = Watched::open(&world).await;
    let created = |result: Result<CommandReservationResult, CommandLedgerError>| {
        assert!(
            matches!(result, Ok(CommandReservationResult::Created(_))),
            "{result:?}"
        );
    };
    created(
        watched
            .store
            .reserve_command(roomy(
                world
                    .owner_request("another-message", AgentCommand::message("Then this."))
                    .await,
            ))
            .await,
    );
    assert_eq!(watched.asked(), Vec::<Document>::new());
    created(
        watched
            .store
            .reserve_command(roomy(world.owner_request("steer-plain", steer()).await))
            .await,
    );
    let asked = watched.asked();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(
        asked[0].get_str("find").unwrap(),
        watched.store.agent_commands.name()
    );
    assert_eq!(
        asked[0].get_document("filter").unwrap(),
        &doc! {
            "agent_id": world.agent.id.as_str(),
            "status": {"$in": crate::store::agent_commands::records::UNFINISHED},
            "record.work.dispatch.turn_sequence": i64::try_from(turn).unwrap(),
            AUTHORITY: {"$regex": "^\\Qguild-launch:\\E"},
        }
    );
    assert_eq!(
        asked[0].get_document("projection").unwrap(),
        &doc! {"_id": 0, AUTHORITY: 1}
    );
    assert_eq!(
        asked[0]
            .get("limit")
            .and_then(|limit| limit.as_i64().or(limit.as_i32().map(i64::from)))
            .map(i64::abs),
        Some(1)
    );
    assert_eq!(
        direct(
            watched
                .store
                .reserve_direct_personal_command(
                    world.direct_request("steer-direct", steer()).await
                )
                .await
        ),
        "committed"
    );
    assert_eq!(watched.asked().len(), 1);
    created(
        watched
            .store
            .reserve_command(roomy(
                world
                    .owner_request("interrupt-plain", AgentCommand::Interrupt)
                    .await,
            ))
            .await,
    );
    assert_eq!(watched.asked(), Vec::<Document>::new());

    // Commands of this Agent that nothing can read leave the owner's
    // Steer as it was, on either path.
    world.unreadable_commands(turn).await;
    let before = world.commands().await;
    created(
        world
            .process
            .store
            .reserve_command(roomy(world.owner_request("steer-plain-2", steer()).await))
            .await,
    );
    assert_eq!(
        direct(
            world
                .process
                .store
                .reserve_direct_personal_command(
                    world.direct_request("steer-direct-2", steer()).await
                )
                .await
        ),
        "committed"
    );
    assert_eq!(world.commands().await, before + 2);
    assert_eq!(world.agent_now().await.conversation.active_turn, Some(turn));
    world.discard().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_launch_wakes_its_paused_sandbox_without_taking_a_start() {
    let world = World::new("guild_launch_wake", limits(5, 20)).await;
    let store = &world.process.store;
    let admitted = world.admit("run-1").await.unwrap();
    let command = world.command(&admitted).await;

    // The Sandbox was quiet and has been paused, with its Agent.
    let mut parent = world.parent_now().await;
    let revision = parent.revision;
    let retained =
        crate::store::sandbox_mongo_integration_tests::released_runtime_revival_tests::paused_retained_sandbox(
            parent.id.as_str(),
        );
    parent.status = SandboxStatus::Paused;
    parent.runtime = None;
    parent.work = SandboxWorkState::settled(at(0));
    parent.lifecycle.home = retained.lifecycle.home;
    parent.lifecycle.suspended_runtime = retained.lifecycle.suspended_runtime;
    parent.lifecycle.home_recovery = retained.lifecycle.home_recovery;
    parent.revision += 1;
    parent.validate().unwrap();
    store.save_sandbox(revision, parent).await.unwrap();
    let mut agent = world.agent_now().await;
    let revision = agent.revision;
    agent.status = AgentStatus::Paused;
    agent.revision += 1;
    store.save_agent(revision, agent).await.unwrap();

    assert_eq!(
        world.process.execution.check_queued(&command).await,
        CommandReadiness::NeedsPreparation
    );
    world.process.work("replica-one", &command).await;
    let waking = world.parent_now().await;
    assert_eq!(waking.status, SandboxStatus::Reviving);
    assert_eq!(
        waking.in_flight_operation().unwrap().op_kind,
        MajorOpKind::ReviveSandbox
    );
    // Waking is not starting: nothing was sent and nothing was counted.
    assert_eq!(world.process.sent(), 0);
    assert_eq!(world.counted().await, (0, 0));
    let rows = world.use_rows().await;
    assert_eq!(rows[0].get_str("state").unwrap(), "admitted");
    assert_eq!(world.command(&admitted).await.work.dispatch, None);

    // Ended meanwhile, the grant wakes nothing.
    let other = World::new("guild_launch_no_wake", limits(5, 20)).await;
    let admitted = other.admit("run-1").await.unwrap();
    let command = other.command(&admitted).await;
    other
        .grants
        .revoke(&other.owner, &other.share.share_id, &other.grant.grant_id)
        .await
        .unwrap();
    assert!(other
        .process
        .authorizer
        .authorize_command_revival(&other.process.execution.access, &command)
        .await
        .is_err());
    other.discard().await;
    world.discard().await;
}

#[path = "guild_launch_ending_tests.rs"]
mod ending;
