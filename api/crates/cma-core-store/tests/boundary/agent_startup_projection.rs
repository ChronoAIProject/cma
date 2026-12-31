use super::{
    agent_log_legacy_proof::{PlainScan, UnansweredStore, Uncounted},
    agent_log_writer_commit::Unstarted,
    agent_startup_claim::operation,
    agent_startup_refusal::{failed, purged, refused},
    command_row_authority::command,
    scripted_server::{accepted, found, matched, server, Commands},
};
use cma_core_store::{
    agent_commands::ApplyError as CommandApplyError,
    agent_log_codec::log_document,
    agent_log_segments::{
        capture::CaptureStore,
        digest,
        log_store::SegmentLogStore,
        publication,
        read_observation::ReadPort,
        startup_failure::{
            attempt::StartupSessions,
            claim::{StartupCommandWitness, StartupHierarchy, StartupStore},
            projection::{
                binding, binding_matches, classification::ApplyError, matches_agent_record,
                publish_starting_change, rules::*, FailedProjection, WITNESS,
            },
        },
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_commit::{AggregateUpdate, PublicationInput, PublicationStore},
        writer_plan::AppendCapacity,
        SegmentCollections, TransactionLogError, FORMAT,
    },
    agent_log_storage::{
        legacy_proof::{LegacyProofStore, LogVisit},
        publication_admission::PublicationIdentity,
        semantic_audit::SemanticAuditTerminal,
        summary::LogSummary,
        INTEGRITY_FIELD,
    },
    guarded::GuardedWriteError,
    sandbox_storage::{
        agent_records::{agent_document, agent_replacement_fields, read_agent, AgentRowRepairs},
        event_append::EventAppendError,
        event_records::event_document,
        sandbox_records::SandboxRowSchema,
    },
    startup_open::{RESOLVED_SKILLS, SKILL_FAILURE, WORKTREE_REFUSAL},
    transaction_terminal::{AdmittedTransaction, GuardedSession, QuarantineCapacity},
    worktrees::{worktree_document, worktree_replacement_fields},
};
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext, RollbackCause};
use cma_sandbox_domain::status::WorktreeStatus;
use futures_util::future::BoxFuture;
use layer2_core::{
    profiles::SkillRef,
    sandbox::{
        agent_io::{
            AdmissionReceipt, CommandFailure, CommandFailureCode, TriggerFirstMessageBinding,
        },
        store::{AgentStartupClaim, SandboxStoreError},
        Agent, AgentLogEntry, AgentLogKind, AgentStatus, FirstMessageRecord, ResolvedAgentSkill,
        Sandbox, SandboxEvent, SandboxEventKind,
    },
    AgentId, SandboxId,
};
use mongodb::{
    bson::{deserialize_from_document, doc, serialize_to_bson, Bson, Document},
    Client, ClientSession, Collection, Database,
};
use std::{
    future::{Future, IntoFuture},
    sync::{atomic::AtomicBool, Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

pub(super) const AT: &str = "2026-09-05T00:00:09Z";
pub(super) const SETTLED: &str = "settled_by";

/// Decode the real Agent row. The repairs of its application are left out.
pub(super) struct AgentRows;

impl ReadPort for AgentRows {
    type Observation = Uncounted;
    const SOURCE_KEY_INDEX: &'static str = "unused";

    fn find(_: &str) -> Uncounted {
        Uncounted
    }
    fn evidence_lag(_: &'static str, _: i64, _: i64) {}
    fn read_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
        let repairs = AgentRowRepairs {
            bind_first_message: |_, _| Ok(()),
            settle_purged_first_message: |_, _| {},
        };
        read_agent(row, repairs)
    }
    fn measure_segmented_point<F>(read: F) -> impl Future<Output = F::Output> + Send
    where
        F: IntoFuture + Send,
        F::IntoFuture: Send,
    {
        read.into_future()
    }
    async fn inspect_source_key_index(_: &Database) -> Result<Vec<Document>, &'static str> {
        Err("no answer")
    }
}

/// The store of an application whose server answers with the rows of one test.
pub(super) struct StartedStore {
    pub(super) base: UnansweredStore,
    sandboxes: Collection<Document>,
    worktrees: Collection<Document>,
    events: Collection<Document>,
    /// The log that a complete scan reads.
    pub(super) entries: Vec<AgentLogEntry>,
    /// The parents that the application reads, one for each read.
    pub(super) parents: Arc<Mutex<Vec<StartupHierarchy>>>,
    pub(super) cleanup: Arc<QuarantineCapacity>,
    /// The admission of a write session waits for this long.
    pub(super) admission: Duration,
    pub(super) binding: Option<TriggerFirstMessageBinding>,
    /// The durable first command, and whether it holds the failure of this startup.
    pub(super) command: Option<(AdmissionReceipt, bool)>,
    /// The first command still waits for its Agent.
    pub(super) pending: bool,
    /// The receiver and the parents are still those that the startup claimed.
    pub(super) held: (bool, bool),
}

impl StartedStore {
    /// A store without a log and without a command on the client of this test.
    pub(super) fn on(client: Client) -> Self {
        let database = client.database("cma");
        Self {
            sandboxes: database.collection("sandboxes"),
            worktrees: database.collection("worktrees"),
            events: database.collection("sandbox_events"),
            cleanup: Arc::new(QuarantineCapacity::with_fallback_client(client.clone())),
            base: UnansweredStore::on(client, true),
            entries: Vec::new(),
            parents: Arc::default(),
            admission: Duration::ZERO,
            binding: None,
            command: None,
            pending: false,
            held: (true, true),
        }
    }
}

impl SegmentLogStore for StartedStore {
    type Reads = AgentRows;

    fn client(&self) -> &Client {
        self.base.client()
    }
    fn agents(&self) -> &Collection<Document> {
        self.base.agents()
    }
    fn agent_log(&self) -> &Collection<Document> {
        self.base.agent_log()
    }
    fn segments(&self) -> &SegmentCollections {
        self.base.segments()
    }
    fn source_key_index(&self) -> &AtomicBool {
        self.base.source_key_index()
    }
    fn active_log_proofs(&self) -> bool {
        true
    }
}

impl SemanticAuditTerminal for StartedStore {
    fn abort<'a>(&'a self, _: &'a mut ClientSession) -> BoxFuture<'a, ()> {
        unreachable!("the scanned log is sound")
    }
    fn quarantine<'a>(&'a self, _: &'a Document) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        unreachable!("the scanned log is sound")
    }
}

impl LegacyProofStore for StartedStore {
    type Caller = bool;

    fn bounded_log_enabled(&self, _: &AgentId) -> bool {
        true
    }
    fn hash_head(&self) -> fn(&[u8]) -> [u8; 32] {
        self.base.hash_head()
    }
    fn disposition_caller() -> bool {
        true
    }
    fn audit_corruption<'a>(
        &'a self,
        _: &'a Agent,
        _: bool,
        _: &'a mut ClientSession,
        _: bool,
    ) -> BoxFuture<'a, ()> {
        unreachable!("the stored proof is sound")
    }
    fn scan_log<'a>(
        &'a self,
        _: bool,
        _: &'a AgentId,
        _: u64,
        _: &'a mut ClientSession,
        _: bool,
        _: &'a mut LogVisit<'a>,
    ) -> BoxFuture<'a, Result<LogSummary, TransactionLogError>> {
        unreachable!("a startup reads its log without a quarantine")
    }
}

impl CaptureStore for StartedStore {
    type Identity = TransactionIdentity;
    type Scan = PlainScan;
    const OTHER: bool = false;

    fn begin_scan(_: bool) -> PlainScan {
        PlainScan
    }
}

impl PublicationStore for StartedStore {
    type Transactions = Unstarted;

    fn replacement_fields(agent: &Agent) -> Result<Document, SandboxStoreError> {
        agent_replacement_fields(agent)
    }
}

impl StartupStore for StartedStore {
    const SETTLED_OPERATION: &'static str = SETTLED;
    /// A Sandbox is only written here, so its row is never decoded.
    const SANDBOX_ROWS: SandboxRowSchema = SandboxRowSchema {
        version: |_| 1,
        read: |_| Err("unread".into()),
        take: |_| Err("unread".into()),
        hydrate: |_, _| Ok(()),
        add_generation: |_, _| Ok(()),
        generation_matches: |_, _| Ok(true),
        quarantined: |_| false,
        detached_home: |_, _| Ok(()),
    };

    fn check_skill_selection(_: &[SkillRef], _: &[ResolvedAgentSkill]) -> Result<(), String> {
        Ok(())
    }
    fn sandboxes(&self) -> &Collection<Document> {
        &self.sandboxes
    }
    fn worktrees(&self) -> &Collection<Document> {
        &self.worktrees
    }
    fn sandbox_events(&self) -> &Collection<Document> {
        &self.events
    }
    async fn complete_log<'a>(
        &'a self,
        agent: &'a Agent,
        _: &'a mut ClientSession,
    ) -> Result<(LogSummary, Vec<AgentLogEntry>), TransactionLogError> {
        assert_eq!(agent.conversation.last_seq, self.entries.len() as u64);
        self.base.effect("scan");
        let summary = LogSummary {
            entry_count: self.entries.len() as u64,
            encoded_bytes: 100,
            ..LogSummary::default()
        };
        Ok((summary, self.entries.clone()))
    }
    async fn append_event<'a>(
        &'a self,
        _: &'a mut ClientSession,
        sandbox: &'a SandboxId,
        at: String,
        kind: SandboxEventKind,
    ) -> Result<SandboxEvent, EventAppendError> {
        self.base.effect("event");
        Ok(SandboxEvent {
            sandbox_id: sandbox.clone(),
            seq: 5,
            appended_at: at,
            kind,
        })
    }
    async fn record_saved<'a>(
        &'a self,
        _: &'a mut ClientSession,
        sandbox: &'a Sandbox,
        expected_revision: u64,
    ) -> Result<(), EventAppendError> {
        assert_eq!(sandbox.revision, expected_revision + 1);
        self.base.effect("usage");
        Ok(())
    }
    async fn first_message_binding<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a mut ClientSession,
    ) -> Result<Option<TriggerFirstMessageBinding>, SandboxStoreError> {
        self.base.effect("binding");
        Ok(self.binding.clone())
    }
    async fn failed_command_matches<'a>(
        &'a self,
        _: &'a mut ClientSession,
        startup: &'a Document,
        fence: u64,
        command: &'a AdmissionReceipt,
        hold: Option<&'a str>,
        failure: &'a CommandFailure,
    ) -> Result<bool, CommandApplyError> {
        let (receipt, failed) = self.command.as_ref().expect("a claimed command");
        assert_eq!(startup.get_str("op_id").unwrap(), "start-test");
        assert_eq!((fence, command, hold), (1, receipt, None));
        assert_eq!(failure.at, AT);
        self.base.effect("command");
        Ok(*failed)
    }
    async fn startup_hierarchy<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a mut ClientSession,
    ) -> Result<Option<StartupHierarchy>, GuardedWriteError> {
        self.base.effect("parents");
        Ok(self.parents.lock().unwrap().pop())
    }
    async fn found_hierarchy<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a mut ClientSession,
    ) -> Result<Option<StartupHierarchy>, GuardedWriteError> {
        self.base.effect("found parents");
        Ok(self.parents.lock().unwrap().pop())
    }
    async fn fence_startup_receiver<'a>(
        &'a self,
        _: &'a AgentId,
        _: &'a str,
        _: Option<u64>,
        _: &'a mut ClientSession,
    ) -> Result<bool, GuardedWriteError> {
        self.base.effect("fence");
        Ok(self.held.0)
    }
    async fn pin_startup_hierarchy<'a>(
        &'a self,
        _: &'a StartupHierarchy,
        _: &'a mut ClientSession,
    ) -> Result<bool, GuardedWriteError> {
        self.base.effect("pin");
        Ok(self.held.1)
    }
    async fn startup_command<'a>(
        &'a self,
        _: &'a Document,
        _: &'a Agent,
        _: &'a mut ClientSession,
    ) -> Result<StartupCommandWitness, GuardedWriteError> {
        Ok(StartupCommandWitness {
            receipt: self.command.as_ref().map(|(receipt, _)| receipt.clone()),
            hold: None,
            pending: self.pending,
        })
    }
    async fn settle_startup_failure<'a>(
        &'a self,
        _: &'a mut ClientSession,
        fence: u64,
        command: &'a AdmissionReceipt,
        hold: Option<&'a str>,
        failure: &'a CommandFailure,
    ) -> Result<(), CommandApplyError> {
        let (receipt, _) = self.command.as_ref().expect("a claimed command");
        assert_eq!((fence, command, hold), (1, receipt, None));
        assert_eq!(failure.code, CommandFailureCode::AgentUnavailable);
        assert_eq!(failure.at, AT);
        self.base.effect("settle");
        Ok(())
    }
}

impl StartupSessions for StartedStore {
    fn session_cleanup(&self) -> &Arc<QuarantineCapacity> {
        &self.cleanup
    }
    fn on_client(&self, client: &Client) -> Self {
        let database = client.database("cma");
        Self {
            base: self.base.with_client(client),
            sandboxes: database.collection("sandboxes"),
            worktrees: database.collection("worktrees"),
            events: database.collection("sandbox_events"),
            entries: self.entries.clone(),
            parents: Arc::clone(&self.parents),
            cleanup: Arc::clone(&self.cleanup),
            admission: self.admission,
            binding: self.binding.clone(),
            command: self.command.clone(),
            pending: self.pending,
            held: self.held,
        }
    }
    async fn admitted_session<'a>(
        &'a self,
        member: &'a str,
        _: Instant,
        operation: &'static str,
    ) -> Result<(GuardedSession, Option<AdmittedTransaction>), SandboxStoreError> {
        assert_eq!(member, "holder");
        self.base.effect(operation);
        tokio::time::sleep(self.admission).await;
        let session = self.client().start_session().await.unwrap();
        Ok((GuardedSession::new(session, false), None))
    }
    async fn in_publication_scope<T>(&self, work: impl Future<Output = T>) -> T {
        self.base.effect("publication");
        work.await
    }
}

/// What the server holds, and how many rows an update matches.
#[derive(Clone, Default)]
pub(super) struct Rows {
    pub(super) agent: Option<Document>,
    pub(super) event: Option<Document>,
    pub(super) tree: Option<Document>,
    pub(super) log: Option<Document>,
    pub(super) matched: i32,
}

pub(super) async fn started(rows: Rows) -> (StartedStore, Commands) {
    let (client, commands) = server(move |name, command| {
        let stored = match command.get_str(name) {
            Ok("agents") => &rows.agent,
            Ok("sandbox_events") => &rows.event,
            Ok("worktrees") => &rows.tree,
            Ok("agent_log") => &rows.log,
            _ => &None,
        };
        match name {
            "find" => found(stored.clone()),
            "update" => matched(rows.matched),
            "insert" => doc! {"ok": 1, "n": 1},
            _ => accepted(),
        }
    })
    .await;
    (StartedStore::on(client), commands)
}

/// The reads and writes of rows, in their order.
pub(super) fn steps(commands: &Commands) -> Vec<(String, String)> {
    let commands = commands.lock().unwrap();
    let step = |command: &Document| {
        let (name, on) = command.iter().next()?;
        let known = ["find", "update", "insert"].contains(&name.as_str());
        known.then(|| (name.clone(), on.as_str().unwrap().to_owned()))
    };
    commands.iter().filter_map(step).collect()
}

pub(super) fn expected(steps: &[(&str, &str)]) -> Vec<(String, String)> {
    let owned = |(name, on): &(&str, &str)| ((*name).to_owned(), (*on).to_owned());
    steps.iter().map(owned).collect()
}

/// The first row that this command sends, below the given field.
pub(super) fn sent(commands: &Commands, name: &str, field: &str) -> Document {
    let commands = commands.lock().unwrap();
    let command = commands.iter().find(|command| command.contains_key(name));
    let rows = command.unwrap().get_array(field).unwrap();
    rows[0].as_document().unwrap().clone()
}

/// A startup whose Agent has only its creation row.
pub(super) fn starting() -> (AgentStartupClaim, OperationContext, AgentLogEntry) {
    let (mut claim, context) = operation();
    claim.agent.profile.content.skills.clear();
    claim.agent.conversation.runtime_generation = None;
    claim.agent.conversation.last_seq = 1;
    let created = AgentLogEntry {
        agent_id: claim.agent.id.clone(),
        seq: 1,
        appended_at: claim.agent.created_at.clone(),
        kind: AgentLogKind::Created {
            workspace_id: claim.agent.workspace_id.clone(),
            worktree_id: claim.agent.creation_worktree_id().clone(),
        },
    };
    (claim, context, created)
}

fn conflict<T: std::fmt::Debug>(result: Result<T, ApplyError>) -> bool {
    match result {
        Ok(_) => false,
        Err(ApplyError::Domain(SandboxStoreError::Conflict)) => true,
        Err(other) => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_starting_change_is_written_with_its_log() {
    assert_eq!(starting_write(true, 0), StartingWrite::Segments);
    assert_eq!(starting_write(true, 2), StartingWrite::Segments);
    assert_eq!(starting_write(false, 0), StartingWrite::Revision);
    assert_eq!(starting_write(false, 1), StartingWrite::Rows);
    assert_eq!(starting_write(false, 2), StartingWrite::Rows);

    let (claim, context, created) = starting();
    let proof = purged(&context);
    let failure = failed(&claim, &context, &proof, RollbackCause::Deadline);
    let reservation = doc! {"authority_fence": 2_i64};
    let end = FailedProjection::new(&claim.agent, &claim.worktree, &failure, &reservation).unwrap();
    assert_eq!(end.agent.status, AgentStatus::Failed);
    assert_eq!((end.agent.conversation.last_seq, end.log.seq), (2, 2));
    assert_eq!(end.worktree.status, WorktreeStatus::Removed);
    assert_eq!((&*end.log.appended_at, &*end.command_failure.at), (AT, AT));
    let witness = end.witness::<StartedStore>(&failure, &reservation).unwrap();
    let row = agent_document(&claim.agent).unwrap();

    // The Agent is matched by its fence and its receipt. Then its log row follows.
    for (count, refused) in [(1, false), (0, true)] {
        let (mut store, commands) = started(Rows {
            matched: count,
            ..Rows::default()
        })
        .await;
        store.entries = vec![created.clone()];
        let mut session = store.client().start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        let written = end
            .publish_agent(&store, &mut scope, &row, &claim.agent, &context, &witness)
            .await;
        assert_eq!(conflict(written), refused);
        assert_eq!(store.base.effects(), ["scan"]);
        let mut order = vec![("update", "agents")];
        order.extend((!refused).then_some(("insert", "agent_log")));
        assert_eq!(steps(&commands), expected(&order));
        let update = sent(&commands, "update", "updates");
        assert_eq!(
            update.get_document("q").unwrap(),
            &doc! {"$and": [
                {"_id": "agt_fixture", "status": "starting", "op_lease.op_fence": 1_i64},
                {WITNESS: &witness},
            ]}
        );
        let fields = update.get_document("u").unwrap();
        let fields = fields.get_document("$set").unwrap();
        assert_eq!(fields.get_str("status").unwrap(), "failed");
        assert_eq!(fields.get_i64("last_seq").unwrap(), 2);
        let integrity = fields.get_document(INTEGRITY_FIELD).unwrap();
        assert_eq!(integrity.get_i64("head_seq").unwrap(), 2);
        if !refused {
            let written = sent(&commands, "insert", "documents");
            assert_eq!(written, log_document(&end.log).unwrap());
        }
    }

    // Without a log row only the Agent moves on, under the filter of its caller.
    let operation = PublicationIdentity {
        key: "revision".into(),
        fingerprint: digest::binary(vec![3; 32]),
        appended_at: AT.into(),
    };
    let mut next = claim.agent.clone();
    next.revision += 1;
    let change = |logs| PublicationInput {
        operation: &operation,
        current: &claim.agent,
        next: &next,
        logs,
        capacity: AppendCapacity::Normal,
        result_digest: publication::result_digest(&next).unwrap(),
    };
    let aggregate = || AggregateUpdate {
        fields: agent_replacement_fields(&next).unwrap(),
        filter: doc! {"_id": "agt_fixture", "caller": true},
    };
    let (store, commands) = started(Rows {
        matched: 1,
        ..Rows::default()
    })
    .await;
    let mut session = store.client().start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    publish_starting_change(&store, &mut scope, &row, change(&[]), aggregate())
        .await
        .unwrap();
    assert!(store.base.effects().is_empty());
    assert_eq!(steps(&commands), expected(&[("update", "agents")]));
    let update = sent(&commands, "update", "updates");
    assert_eq!(update.get_document("q").unwrap(), &aggregate().filter);
    assert_eq!(
        update.get_document("u").unwrap(),
        &doc! {"$set": aggregate().fields}
    );

    // A log with segments belongs to its own writer, which reads the Agent first.
    let mut segmented = row.clone();
    segmented.extend(doc! {
        "document_schema_version": 2_i64, "agent_log_format": FORMAT,
        "agent_log_incarnation": digest::incarnation(&claim.agent),
        "agent_log_head_revision": 1_i64,
    });
    let (store, commands) = started(Rows::default()).await;
    let mut session = store.client().start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let published =
        publish_starting_change(&store, &mut scope, &segmented, change(&[]), aggregate()).await;
    assert!(matches!(published, Err(ApplyError::Domain(_))));
    assert!(store.base.effects().is_empty());
    let steps = steps(&commands);
    assert!(!steps.is_empty() && steps.iter().all(|(name, _)| name == "find"));
}

#[tokio::test]
async fn only_a_worktree_in_creation_fails_with_its_startup() {
    use WorktreeStatus::{Creating, Failed, Ready, Removed, Removing};
    for (status, may_fail) in [
        (Creating, true),
        (Ready, false),
        (Failed, false),
        (Removing, false),
        (Removed, false),
    ] {
        assert_eq!(worktree_may_fail(status), may_fail);
    }
    let (claim, context, _) = starting();
    let proof = refused(&context, true);
    let failure = failed(&claim, &context, &proof, RollbackCause::Deadline);
    let mut ready = claim.worktree.clone();
    ready.status = Ready;
    let refused = FailedProjection::new(&claim.agent, &ready, &failure, &doc! {}).map(|_| ());
    assert!(conflict(refused));
    let mut full = claim.agent.clone();
    full.conversation.last_seq = u64::MAX;
    let purge = purged(&context);
    let failure = failed(&claim, &context, &purge, RollbackCause::Deadline);
    let refused = FailedProjection::new(&full, &claim.worktree, &failure, &doc! {}).map(|_| ());
    assert!(matches!(
        refused,
        Err(ApplyError::Domain(SandboxStoreError::SequenceConflict))
    ));

    // The write names the whole claimed Worktree.
    let end = FailedProjection::new(&claim.agent, &claim.worktree, &failure, &doc! {}).unwrap();
    for (count, refused) in [(1, false), (0, true), (2, true)] {
        let (store, commands) = started(Rows {
            matched: count,
            ..Rows::default()
        })
        .await;
        let mut session = store.client().start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        let written = end
            .publish_worktree(&store, &mut scope, &claim.worktree)
            .await;
        assert_eq!(conflict(written), refused);
        assert_eq!(steps(&commands), expected(&[("update", "worktrees")]));
        let update = sent(&commands, "update", "updates");
        assert_eq!(
            update.get_document("q").unwrap(),
            &doc! {
                "_id": "wkt_fixture", "status": "creating", "revision": 1_i64,
                "record": serialize_to_bson(&claim.worktree).unwrap(),
            }
        );
        let fields = worktree_replacement_fields(&end.worktree).unwrap();
        assert_eq!(update.get_document("u").unwrap(), &doc! {"$set": fields});
    }
}

/// A finished startup as its rows are stored.
struct Ended {
    claim: AgentStartupClaim,
    context: OperationContext,
    reservation: Document,
    rows: Rows,
    command: Option<(AdmissionReceipt, bool)>,
}

impl Ended {
    fn receipt(&mut self) -> &mut Document {
        let row = self.rows.agent.as_mut().unwrap();
        row.get_document_mut(WITNESS).unwrap()
    }
    fn bound(&mut self) -> &mut Document {
        self.receipt().get_document_mut("reservation").unwrap()
    }
    fn agent(&mut self) -> &mut Document {
        self.rows.agent.as_mut().unwrap()
    }
}

/// End this startup and store what its transaction writes.
fn ended(command: Option<(AdmissionReceipt, bool)>) -> Ended {
    let (mut claim, context, _) = starting();
    claim.first_command = command.as_ref().map(|(receipt, _)| receipt.clone());
    let proof = purged(&context);
    let reservation = doc! {"operation_id": "start-test", "authority_fence": 2_i64};
    let mut bound = reservation.clone();
    bound.insert("open_payload_sha256", Bson::Null);
    let failure = failed(&claim, &context, &proof, RollbackCause::Deadline);
    let end = FailedProjection::new(&claim.agent, &claim.worktree, &failure, &bound).unwrap();
    let event = SandboxEvent {
        sandbox_id: claim.agent.sandbox_id.clone(),
        seq: 5,
        appended_at: AT.into(),
        kind: end.event_kind(),
    };
    let mut witness = end.witness::<StartedStore>(&failure, &bound).unwrap();
    witness.insert("sandbox_event", serialize_to_bson(&event).unwrap());
    let mut row = agent_document(&end.agent).unwrap();
    row.insert(SETTLED, witness.get(SETTLED).unwrap().clone());
    row.insert(WITNESS, witness);
    row.insert("op_lease", doc! {"op_fence": 1_i64});
    Ended {
        rows: Rows {
            agent: Some(row),
            event: Some(event_document(&event).unwrap()),
            tree: Some(worktree_document(&end.worktree).unwrap()),
            log: Some(log_document(&end.log).unwrap()),
            matched: 0,
        },
        claim,
        context,
        reservation,
        command,
    }
}

/// Read this end again with a later attempt of the same operation.
async fn confirmed(ended: &Ended) -> (&'static str, Vec<(String, String)>, Vec<&'static str>) {
    let (mut store, commands) = started(ended.rows.clone()).await;
    store.command.clone_from(&ended.command);
    let mut session = store.client().start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let proof = purged(&ended.context);
    let mut later = failed(
        &ended.claim,
        &ended.context,
        &proof,
        RollbackCause::Deadline,
    );
    later.appended_at = "2026-09-05T00:07:00Z".into();
    let read = later
        .read_witness(&store, &mut scope, &ended.reservation)
        .await;
    let seen = match read {
        Ok(None) => "unconfirmed",
        Ok(Some(Confirmed::Replayed(()))) => "replayed",
        Ok(Some(Confirmed::StaleFence)) => "stale",
        Ok(Some(Confirmed::Superseded)) => "superseded",
        Ok(Some(Confirmed::Applied(()))) => "applied",
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(_))) => "corrupt",
        Err(error) => panic!("{error:?}"),
    };
    (seen, steps(&commands), store.base.effects())
}

async fn seen(change: impl FnOnce(&mut Ended)) -> &'static str {
    let mut ended = ended(None);
    change(&mut ended);
    confirmed(&ended).await.0
}

#[tokio::test]
async fn an_end_records_its_open_request() {
    for (stored, recorded) in [
        (StoredDigest::Absent, false),
        (StoredDigest::Null, true),
        (StoredDigest::Text(&[b'a'; 64]), true),
        (StoredDigest::Text(&[b'F'; 64]), true),
        (StoredDigest::Text(&[b'g'; 64]), false),
        (StoredDigest::Text(&[b'a'; 63]), false),
        (StoredDigest::Text(&[b'a'; 65]), false),
        (StoredDigest::Text(b""), false),
        (StoredDigest::Other, false),
    ] {
        assert_eq!(digest_recorded(stored), recorded);
    }
    let digest = |value: Option<Bson>| {
        move |ended: &mut Ended| {
            ended.bound().remove("open_payload_sha256");
            if let Some(value) = value {
                ended.bound().insert("open_payload_sha256", value);
            }
        }
    };
    let text = |byte: &str, count| Some(Bson::String(byte.repeat(count)));
    for (stored, expected) in [
        (Some(Bson::Null), "replayed"),
        (text("a", 64), "replayed"),
        (text("A", 64), "replayed"),
        (text("g", 64), "unconfirmed"),
        (text("a", 63), "unconfirmed"),
        (Some(Bson::Int64(1)), "unconfirmed"),
        (None, "unconfirmed"),
    ] {
        assert_eq!(seen(digest(stored.clone())).await, expected, "{stored:?}");
    }
}

#[tokio::test]
async fn an_end_leaves_nothing_of_its_startup() {
    let removed = StartupRemains {
        open_request: false,
        open_receiver: false,
        skills: false,
        skill_refusal: false,
        checkout_refusal: false,
    };
    let same = |left: &u8, right: &u8| left == right;
    assert!(startup_ended(&1, &1, removed, same));
    assert!(!startup_ended(&1, &2, removed, same));
    for field in [
        "startup_open_payload",
        "startup_open_provenance",
        RESOLVED_SKILLS,
        SKILL_FAILURE,
        WORKTREE_REFUSAL,
    ] {
        // Even an empty field shows that the end did not write this row.
        let left = seen(|ended| {
            ended.agent().insert(field, Bson::Null);
        });
        assert_eq!(left.await, "unconfirmed", "{field}");
    }
    let other = seen(|ended| {
        ended.reservation.insert("operation_id", "other");
    });
    assert_eq!(other.await, "unconfirmed");
}

#[test]
fn recorded_skills_never_change_claimed_ones() {
    let same = |claimed: &u8, recorded: &u8| claimed == recorded;
    assert!(recorded_skills_fit(None, &1, same));
    assert!(recorded_skills_fit(Some(&1), &1, same));
    assert!(!recorded_skills_fit(Some(&2), &1, same));
}

#[tokio::test]
async fn an_absent_row_was_not_written() {
    let same = |stored: &u8, own: &u8| stored == own;
    assert!(row_written(Some(&1), &1, same));
    assert!(!row_written(Some(&2), &1, same) && !row_written(None, &1, same));

    // The fence, the Agent, then the event, the Worktree and the log row.
    let (read, order, effects) = confirmed(&ended(None)).await;
    assert_eq!((read, effects), ("replayed", vec!["binding"]));
    let reads = [
        ("find", "agents"),
        ("find", "agents"),
        ("find", "sandbox_events"),
        ("find", "worktrees"),
        ("find", "agents"),
        ("find", "agent_log"),
    ];
    assert_eq!(order, expected(&reads));
    let changes: [(fn(&mut Ended), usize); 6] = [
        (|ended| ended.rows.event = None, 3),
        (
            |ended| {
                let mut event = end_event(ended);
                event.appended_at = "2026-09-05T00:00:10Z".into();
                ended.rows.event = Some(event_document(&event).unwrap());
            },
            3,
        ),
        (|ended| ended.rows.tree = None, 4),
        (
            |ended| ended.rows.tree = Some(worktree_document(&ended.claim.worktree).unwrap()),
            4,
        ),
        (|ended| ended.rows.log = None, 6),
        (
            |ended| {
                let entry = AgentLogEntry {
                    agent_id: ended.claim.agent.id.clone(),
                    seq: 2,
                    appended_at: AT.into(),
                    kind: AgentLogKind::StatusChanged {
                        from: AgentStatus::Ready,
                        to: AgentStatus::Failed,
                    },
                };
                ended.rows.log = Some(log_document(&entry).unwrap());
            },
            6,
        ),
    ];
    for (index, (change, count)) in changes.into_iter().enumerate() {
        let mut ended = ended(None);
        change(&mut ended);
        let (read, order, _) = confirmed(&ended).await;
        assert_eq!(read, "unconfirmed", "change {index}");
        assert_eq!(order, expected(&reads[..count]), "change {index}");
    }
}

fn end_event(ended: &mut Ended) -> SandboxEvent {
    let event = ended.receipt().get_document("sandbox_event").unwrap();
    deserialize_from_document(event.clone()).unwrap()
}

#[tokio::test]
async fn a_receipt_needs_its_settled_operation() {
    let equal = |stored: &u8, own: &u8| stored == own;
    let fits = |receipt, operation| receipt_fits(receipt, operation, equal, equal);
    assert!(fits((&1, &1), (Some(&2), Some(&2))));
    assert!(!fits((&1, &3), (Some(&2), Some(&2))));
    assert!(!fits((&1, &1), (Some(&2), Some(&3))));
    assert!(!fits((&1, &1), (None, Some(&2))) && !fits((&1, &1), (None, None)));

    let changes: [(&str, fn(&mut Ended)); 9] = [
        ("no settled operation", |ended| {
            ended.agent().remove(SETTLED);
        }),
        ("another settled operation", |ended| {
            ended
                .agent()
                .insert(SETTLED, doc! {"operation_id": "other"});
        }),
        ("another operation in the receipt", |ended| {
            ended
                .receipt()
                .insert(SETTLED, doc! {"operation_id": "other"});
        }),
        ("another cause", |ended| {
            ended.receipt().insert("rollback_cause", "effect_refused");
        }),
        ("another purge", |ended| {
            ended.receipt().insert("purge_proof", Bson::Null);
        }),
        ("another field", |ended| {
            ended.receipt().insert("other", 1_i32);
        }),
        ("no event", |ended| {
            ended.receipt().remove("sandbox_event");
        }),
        ("no failure", |ended| {
            ended.receipt().remove("command_failure");
        }),
        ("no receipt", |ended| {
            ended.agent().remove(WITNESS);
        }),
    ];
    for (what, change) in changes {
        assert_eq!(seen(change).await, "unconfirmed", "{what}");
    }

    // The fence is read before any receipt.
    for fence in [0_i64, 2] {
        let read = seen(|ended| {
            let lease = ended.agent().get_document_mut("op_lease").unwrap();
            lease.insert("op_fence", fence);
        });
        assert_eq!(read.await, "stale", "fence {fence}");
    }
    assert_eq!(seen(|ended| ended.rows.agent = None).await, "superseded");

    // A claimed command must hold the failure of this startup.
    for (failed, expected) in [(true, "replayed"), (false, "unconfirmed")] {
        let ended = ended(Some((command().receipt, failed)));
        let (read, _, effects) = confirmed(&ended).await;
        assert_eq!((read, effects), (expected, vec!["binding", "command"]));
    }
}

/// A Trigger binding of the first message with this queue time.
pub(super) fn trigger_binding(queued_at: &str) -> TriggerFirstMessageBinding {
    deserialize_from_document(doc! {
        "schema_version": 1_i32, "creation_key": "create-fixture",
        "creation_fingerprint": "c".repeat(64), "agent_created_at": AT,
        "sandbox_created_at": AT, "profile_digest": "d".repeat(64),
        "workspace_id": "wks_fixture", "worktree_id": "wkt_fixture",
        "sandbox_id": "sbx_lifecycle", "origin_key": "origin",
        "payload_sha256": "a".repeat(64), "queued_at": queued_at,
        "receipt": serialize_to_bson(&command().receipt).unwrap(),
        "key_sha256": "b".repeat(64), "queue_deadline": "2026-09-05T01:00:00Z",
    })
    .unwrap()
}

#[tokio::test]
async fn a_first_message_keeps_its_claimed_binding() {
    let same = |held: &u8, claimed: &u8| held == claimed;
    assert!(binding_kept(None, None, same));
    assert!(binding_kept(Some(&1), Some(&1), same));
    assert!(!binding_kept(Some(&2), Some(&1), same));
    assert!(!binding_kept(Some(&1), None, same) && !binding_kept(None, Some(&1), same));

    let (own, other) = (trigger_binding(AT), trigger_binding("2026-09-05T00:00:10Z"));
    let (claim, ..) = starting();
    let holding = |held: &Option<TriggerFirstMessageBinding>| {
        let mut agent = claim.agent.clone();
        let mut first = FirstMessageRecord::new(&agent.creation_key, "Inspect", AT).unwrap();
        first.common_binding.clone_from(held);
        agent.conversation.first_message = Some(first);
        assert_eq!(binding(&agent), held.as_ref());
        agent
    };
    let (own, other) = (Some(own), Some(other));
    let (mut store, _) = started(Rows::default()).await;
    let mut session = store.client().start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    for (held, claimed, permanent, kept, read) in [
        (&None, &None, &None, true, true),
        (&own, &own, &own, true, true),
        (&own, &own, &None, false, true),
        (&own, &own, &other, false, true),
        (&None, &None, &own, false, true),
        (&other, &own, &own, false, false),
        (&None, &own, &own, false, false),
        (&own, &None, &own, false, false),
    ] {
        store.binding.clone_from(permanent);
        let (current, expected) = (holding(held), holding(claimed));
        let matches = binding_matches(&store, &mut scope, &current, &expected).await;
        assert_eq!(matches.unwrap(), kept);
        let effects: &[&str] = if read { &["binding"] } else { &[] };
        assert_eq!(store.base.effects(), effects);
    }
    // Another record is refused before any binding is read.
    store.binding.clone_from(&own);
    let (current, mut newer) = (holding(&own), holding(&own));
    let matches = matches_agent_record(&store, &mut scope, &current, &newer).await;
    assert!(matches.unwrap());
    assert_eq!(store.base.effects(), ["binding"]);
    newer.revision += 1;
    let matches = matches_agent_record(&store, &mut scope, &current, &newer).await;
    assert!(!matches.unwrap());
    assert!(store.base.effects().is_empty());
}
