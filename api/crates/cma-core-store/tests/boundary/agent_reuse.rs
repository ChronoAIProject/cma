//! The reuse of an Agent for an admission: who may take which Agent, and what the reuse writes.
use super::{
    adoption_store::refusal,
    adoption_witness::starting,
    agent_admission::{first_message, request},
    agent_first_command::{lease, new_command, onboarding, read_policy, trigger, Evidence},
    agent_log_legacy_proof::agent_at,
    agent_log_segment_readback::published,
    agent_reuse_history::{log, segmented, statement, LAST},
    history_log::HistoryLog,
    mongo_peer::{found, Peer},
    pending_adoption::{sandbox, workspace, worktree},
    recorded_publication::recorded,
};
use cma_core_store::{
    agent_admission::{
        binding_id,
        first_command::{EvidenceRows, ReservationWork},
        input_evidence,
        records::{bound_query, AdmissionReceipt},
        reuse::{rules::*, *},
        ADMISSION_INPUT,
    },
    agent_admission_errors::ApplyError,
    agent_log_segments::transaction_scope::TransactionScope,
    worktrees::worktree_document,
};
use cma_kit_mongo::record_bson;
use layer2_core::{
    capabilities::{RuntimeCapabilities, RuntimeCapability},
    profiles::AgentProfileRef,
    sandbox::{
        store::{AgentAdmission, AgentCreation, SandboxStoreError},
        Agent, AgentLogEntry, AgentOrigin, AgentStatus, Workspace, WorkspaceStatus,
    },
};
use mongodb::{
    bson::{bson, doc, serialize_to_document, Document},
    Collection,
};
use std::sync::atomic::{AtomicUsize, Ordering};

const PROFILE: AgentOrigin = AgentOrigin::WorkspaceProfile { index: 0 };

/// One request for a reuse, and what the database holds for it.
#[derive(Clone)]
struct Case {
    admission: AgentAdmission,
    workspace: Workspace,
    requested: bool,
    agent: Agent,
    log: Vec<AgentLogEntry>,
    /// The rows besides the Agent and its Worktree, by their collection.
    rows: Vec<(&'static str, Document)>,
    /// The update of a collection, by its number, that finds no row.
    lost: Option<(&'static str, usize)>,
    revives: bool,
}

/// What the reuse answered, wrote and scanned.
struct Outcome {
    receipt: Result<Option<AdmissionReceipt>, &'static str>,
    sent: Vec<Document>,
    scans: usize,
}

impl Case {
    fn new(origin: AgentOrigin, requested: bool, mut agent: Agent) -> Self {
        agent.conversation.last_seq = LAST;
        let mut admission = request();
        admission.capabilities = RuntimeCapabilities::new([RuntimeCapability::Conversation]);
        admission.origin = origin;
        let mut workspace = workspace();
        workspace.status = WorkspaceStatus::Ready;
        workspace.resolved_commit = Some("f".repeat(40));
        let profile = &admission.profile;
        workspace.profile.content.agent_profiles =
            vec![AgentProfileRef::new(profile.id.clone(), profile.revision)];
        Self {
            log: log(&agent, None),
            admission,
            workspace,
            requested,
            agent,
            rows: vec![],
            lost: None,
            revives: false,
        }
    }

    /// A Trigger asks for the reuse of a Ready Agent and brings a first message.
    fn requested() -> Self {
        let mut case = Self::new(trigger(), true, agent_at(LAST));
        let mut message = first_message("Reused fixture input.");
        message.desktop = true;
        case.admission.first_message = Some(message);
        case
    }

    /// The same for an Agent that is still starting.
    fn starting() -> Self {
        let mut case = Self::requested();
        case.agent = starting();
        case.agent.conversation.last_seq = LAST;
        case
    }

    /// A Trigger finds a prepared Agent.
    fn prepared() -> Self {
        let mut agent = agent_at(LAST);
        agent.origin = PROFILE;
        agent.work.warm_conversation_id = Some("warm".into());
        let mut case = Self::new(trigger(), false, agent);
        case.admission.first_message = Some(first_message("First fixture input."));
        case
    }

    /// A Workspace profile finds the ended Agent of a Trigger in its place.
    fn filled() -> Self {
        let mut agent = agent_at(LAST);
        agent.origin = trigger();
        agent.creation_key = "trigger-profile:fixture".into();
        agent.status = AgentStatus::Stopped;
        let mut case = Self::new(PROFILE, false, agent);
        case.admission.creation_key = format!("workspace-profile:{}:0", case.workspace.id);
        case
    }

    fn with(&self, change: impl FnOnce(&mut Self)) -> Self {
        let mut changed = self.clone();
        change(&mut changed);
        changed
    }

    fn holding(&self, collection: &'static str) -> Self {
        self.with(|case| case.rows.push((collection, doc! {"_id": "row"})))
    }

    /// The rows of an Agent whose log has no segments.
    fn legacy(&self) -> Vec<(&'static str, Document)> {
        let mut row = doc! {
            "_id": self.agent.id.as_str(), "document_schema_version": 1_i64,
            "record": record_bson(&self.agent).unwrap(),
        };
        if self.agent.status == AgentStatus::Starting {
            row.insert("op_lease", lease("start_agent", 3));
        }
        vec![("agents", row)]
    }

    async fn run(&self) -> Outcome {
        self.run_on(self.legacy()).await
    }

    async fn run_on(&self, mut rows: Vec<(&'static str, Document)>) -> Outcome {
        let owned = worktree(&self.agent);
        rows.push(("worktrees", worktree_document(&owned).unwrap()));
        rows.extend(self.rows.iter().cloned());
        if self.revives {
            rows.push(("advance_fixture", doc! {"_id": "revived"}));
        }
        let (lost, updates) = (self.lost, AtomicUsize::new(0));
        let peer = Peer::start(move |command| {
            if let Ok(collection) = command.get_str("update") {
                let mut matched = 1;
                if let Some((at, number)) = lost {
                    if at == collection && updates.fetch_add(1, Ordering::SeqCst) + 1 == number {
                        matched = 0;
                    }
                }
                return Some(doc! {"ok": 1, "n": matched, "nModified": matched});
            }
            let collection = command.get_str("find").ok()?.to_owned();
            // A read without a position asks for rows outside of the source log.
            let filter = command.get_document("filter").unwrap();
            let outside = collection == "agent_log" && !filter.contains_key("seq");
            let rows = rows.iter().filter(|(at, _)| *at == collection && !outside);
            found(command, rows.map(|(_, row)| row.clone()).collect())
        })
        .await;
        let store = HistoryLog::new(&peer, Ok(self.log.clone()));
        let (core, evidence) = (peer.store(), Evidence::new(&peer));
        let policies = fixture(&store, "resource_policies");
        let sandbox = sandbox();
        let work = ReuseWork {
            core: &core,
            log: store.logs(),
            evidence: evidence.rows(),
            reservation: reservation(&store, evidence.rows(), &policies),
            advance_sandbox: |store, admission, sandbox, workspace, scope| {
                Box::pin(async move {
                    let asked = doc! {
                        "key": &admission.creation_key, "sandbox": sandbox.id.as_str(),
                        "workspace_revision": workspace.revision as i64,
                    };
                    let revived = fixture(store, "advance_fixture");
                    let revived = revived.find_one(asked).session(scope.session()).await;
                    Ok(revived.map_err(ApplyError::Driver)?.is_some())
                })
            },
            attach_message: |store, launch, admission, agent, fence, session| {
                Box::pin(async move {
                    assert!(launch.is_none());
                    let asked = doc! {
                        "key": &admission.creation_key, "agent": agent.id.as_str(),
                        "fence": fence.map(|fence| fence as i64),
                    };
                    let attached = fixture(store, "attach_fixture");
                    let attached = attached.find_one(asked).session(session).await;
                    if attached.map_err(ApplyError::Driver)?.is_none() {
                        agent.conversation.first_message =
                            onboarding().0.conversation.first_message;
                    }
                    Ok(())
                })
            },
        };
        let request = ReuseRequest {
            admission: &self.admission,
            workspace: &self.workspace,
            sandbox: &sandbox,
            requested: self.requested,
            launch: None,
        };
        let mut session = peer.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        peer.sent();
        let receipt = reuse(work, request, &mut scope).await;
        Outcome {
            receipt: receipt.map_err(category),
            sent: peer.sent(),
            scans: store.scans().len(),
        }
    }

    /// The category of the refusal, and the number of writes before it.
    async fn refused(&self) -> (&'static str, usize) {
        let outcome = self.run().await;
        let writes = outcome.sent.iter().filter(|command| writes(command));
        (outcome.receipt.err().unwrap(), writes.count())
    }
}

fn writes(command: &Document) -> bool {
    command.contains_key("update") || command.contains_key("insert")
}

pub(super) fn fixture(store: &HistoryLog, collection: &str) -> Collection<Document> {
    store
        .base
        .client
        .database("peer_fixture")
        .collection(collection)
}

/// Reservations that no message of a Trigger asks for.
pub(super) fn reservation<'c>(
    store: &'c HistoryLog,
    rows: EvidenceRows<'c>,
    policies: &'c Collection<Document>,
) -> ReservationWork<'c, HistoryLog> {
    ReservationWork {
        store,
        agents: rows.agents,
        policies,
        read_policy,
        reserve_startup: |_, _, _, _| Box::pin(async { Ok(new_command()) }),
        reserve: |_, _, _, _| Box::pin(async { Ok(new_command()) }),
    }
}

fn category(error: ApplyError) -> &'static str {
    match error {
        ApplyError::Domain(SandboxStoreError::WorkspaceNotReady) => "workspace",
        ApplyError::Domain(SandboxStoreError::NotFound) => "missing",
        other => refusal(other),
    }
}

impl Outcome {
    /// Each command with its collection.
    fn commands(&self) -> Vec<(&str, &str)> {
        let commands = self.sent.iter().map(|command| {
            let name = command.keys().next().unwrap().as_str();
            (name, command.get_str(name).unwrap())
        });
        commands.collect()
    }

    fn command(&self, name: &str, collection: &str, number: usize) -> &Document {
        let named = |command: &&Document| command.get_str(name).ok() == Some(collection);
        self.sent.iter().filter(named).nth(number).unwrap()
    }

    fn row(&self, collection: &str) -> &Document {
        let rows = self.command("insert", collection, 0);
        let [row] = &rows.get_array("documents").unwrap()[..] else {
            panic!("one row")
        };
        row.as_document().unwrap()
    }

    fn creation(&self) -> &AgentCreation {
        match self.receipt.as_ref().unwrap().as_ref().unwrap() {
            AdmissionReceipt::Reused(receipt) => &receipt.creation,
            AdmissionReceipt::Existing(creation) => creation,
            AdmissionReceipt::Created(_) => panic!("no Agent is created here"),
        }
    }

    fn none(&self) -> bool {
        matches!(self.receipt, Ok(None))
    }
}

#[tokio::test]
async fn every_origin_has_its_way_to_an_agent() {
    use ReuseMode::{Filled, Prepared, Requested};
    let lifecycle = AgentOrigin::Lifecycle {
        operation_id: "revive".into(),
    };
    for (origin, name, own) in [
        (trigger(), ReuseOrigin::Trigger, Some(Prepared)),
        (PROFILE, ReuseOrigin::Profile, Some(Filled)),
        (AgentOrigin::Manual, ReuseOrigin::Other, None),
        (lifecycle.clone(), ReuseOrigin::Other, None),
    ] {
        assert_eq!(reuse_origin(&origin), name);
        assert_eq!(reuse_mode(false, name), own);
        assert_eq!(reuse_mode(true, name), Some(Requested));
    }
    // Such a request creates a new Agent without a look at the present ones.
    for origin in [AgentOrigin::Manual, lifecycle] {
        let outcome = Case::new(origin, false, agent_at(LAST)).run().await;
        assert!(outcome.none() && outcome.sent.is_empty());
    }
}

#[test]
fn every_way_of_reuse_has_its_own_candidates() {
    let (admission, workspace) = (request(), workspace());
    let live = ["starting", "ready", "working", "waiting_approval", "paused"];
    let common = doc! {
        "owner": "owner", "workspace_id": "wks_fixture",
        "record.profile.id": "agp_lifecycle", "record.profile.digest": "d".repeat(64),
        "channel_reuse_cleanup_admission": {"$exists": false},
    };
    let mut requested = common.clone();
    requested.insert("status", doc! {"$in": live.to_vec()});
    requested.insert("record.requested_stop_reason", doc! {"$exists": false});
    let mut prepared = requested.clone();
    prepared.extend(doc! {
        "record.origin.type": "workspace_profile",
        "record.work.warm_conversation_id": {"$exists": true},
        "record.conversation.first_message": {"$exists": false},
    });
    let mut filled = common;
    filled.insert("record.origin.type", "trigger");
    let marks = bson!([
        {"creation_key": {"$regex": "^trigger-profile:"}},
        {"record.work.warm_conversation_id": {"$exists": true}},
    ]);
    filled.insert("$or", marks);
    for (mode, expected) in [
        (ReuseMode::Requested, requested),
        (ReuseMode::Prepared, prepared),
        (ReuseMode::Filled, filled),
    ] {
        assert_eq!(candidate_query(&admission, &workspace, mode), expected);
    }
}

#[test]
fn an_origin_is_searched_by_its_stored_name() {
    for (origin, stored) in [
        (CandidateOrigin::Profile, PROFILE),
        (CandidateOrigin::Trigger, trigger()),
    ] {
        let record = record_bson(&stored).unwrap();
        let name = record.as_document().unwrap().get_str("type").unwrap();
        assert_eq!(stored_origin(origin), Some(name));
    }
    assert_eq!(stored_origin(CandidateOrigin::Any), None);
}

#[tokio::test]
async fn a_reuse_of_a_starting_agent_writes_in_one_order() {
    let mut case = Case::starting();
    case.revives = true;
    let outcome = case.run().await;
    assert_eq!(
        outcome.commands(),
        [
            // The Workspace is held before the search, and the Agent before its use is read.
            ("update", "workspaces"),
            ("find", "agents"),
            ("update", "agents"),
            // The log of the fixture has no trusted checkpoint, so its audit reads the Agent.
            ("find", "agents"),
            ("find", "agent_commands"),
            ("insert", "agent_log"),
            ("update", "agents"),
            ("insert", "agent_reuse_bindings"),
            ("update", "workspaces"),
            ("find", "advance_fixture"),
            ("find", "agents"),
            ("find", "attach_fixture"),
            // The evidence of the startup, and then its name on the binding.
            ("find", "agents"),
            ("find", "model_budget"),
            ("update", "agents"),
            ("update", "agent_reuse_bindings"),
            // The revival may have changed the Agent.
            ("find", "agents"),
            ("find", "worktrees"),
        ]
    );
    let hold = statement(outcome.command("update", "workspaces", 0));
    let expected = doc! {
        "_id": "wks_fixture", "revision": 2_i64,
        "channel_reuse_cleanup_execution": {"$exists": false},
        "owned_workspace_cleanup_admission_v1": {"$exists": false},
    };
    let raise = |field: &str| doc! {"$inc": {field: 1_i64}};
    assert_eq!(hold, (expected, raise("owned_workspace_admission_fence")));
    let search = outcome.command("find", "agents", 0);
    let query = candidate_query(&case.admission, &case.workspace, ReuseMode::Requested);
    assert_eq!(search.get_document("filter").unwrap(), &query);
    let newest = doc! {"record.created_at": -1, "_id": -1};
    assert_eq!(search.get_document("sort").unwrap(), &newest);
    let hold = statement(outcome.command("update", "agents", 0));
    let expected = doc! {
        "_id": "agt_fixture", "revision": case.agent.revision as i64,
        "channel_reuse_cleanup_admission": {"$exists": false},
    };
    assert_eq!(hold, (expected, raise("agent_reuse_admission_fence")));

    let asked = |collection| {
        let find = outcome.command("find", collection, 0);
        find.get_document("filter").unwrap().clone()
    };
    let parents =
        doc! {"key": "create-fixture", "sandbox": "sbx_lifecycle", "workspace_revision": 2_i64};
    assert_eq!(asked("advance_fixture"), parents);
    let message = doc! {"key": "create-fixture", "agent": "agt_fixture", "fence": 3_i64};
    assert_eq!(asked("attach_fixture"), message);
    let (filter, change) = statement(outcome.command("update", "agent_reuse_bindings", 0));
    let expected = doc! {
        "_id": binding_id(&case.admission).unwrap(), "agent_id": "agt_fixture",
        "startup_first_command": {"$exists": false},
    };
    assert_eq!(filter, expected);
    let command = onboarding().2.receipt.envelope.command_id;
    let named = doc! {"$set": {"startup_first_command": command.as_str()}};
    assert_eq!(change, named);
    // The stored Agent answers, because a revival can give it a lease.
    assert_eq!(outcome.creation().agent.revision, case.agent.revision);
}

#[tokio::test]
async fn a_reuse_without_its_rows_is_refused() {
    let case = Case::starting();
    let lost = |collection, number| case.with(|case| case.lost = Some((collection, number)));
    for (case, expected) in [
        (lost("workspaces", 1), ("workspace", 1)),
        (lost("agents", 1), ("conflict", 2)),
        (lost("agents", 2), ("conflict", 4)),
        (lost("workspaces", 2), ("conflict", 6)),
        (lost("agents", 3), ("conflict", 7)),
        (lost("agent_reuse_bindings", 1), ("conflict", 8)),
        // The Workspace has no next revision, or the message no command.
        (
            case.with(|case| case.workspace.revision = u64::MAX),
            ("conflict", 5),
        ),
        (case.holding("attach_fixture"), ("conflict", 6)),
    ] {
        assert_eq!(case.refused().await, expected, "{:?}", case.lost);
    }
    // An Agent that does not fit is not held.
    let other = case.with(|case| case.agent.owner.0 = "other".into());
    let outcome = other.run().await;
    assert!(outcome.none());
    assert_eq!(
        outcome.commands(),
        [("update", "workspaces"), ("find", "agents")]
    );
    let outcome = case.run_on(vec![]).await;
    assert!(outcome.none());
    assert_eq!(outcome.sent.len(), 2);
}

#[tokio::test]
async fn a_prepared_agent_is_taken_only_unused() {
    let prepared = Case::prepared();
    let outcome = prepared.run().await;
    assert_eq!(outcome.creation().agent.id, prepared.agent.id);
    assert_eq!(outcome.scans, 1);
    assert_eq!(
        outcome.commands()[3],
        ("find", "agent_reuse_bindings"),
        "the binding is read after the Agent is held"
    );
    let asked = outcome.command("find", "agent_reuse_bindings", 0);
    let of_agent = doc! {"agent_id": "agt_fixture"};
    assert_eq!(asked.get_document("filter").unwrap(), &of_agent);

    let written = prepared.with(|case| case.log = log(&case.agent, Some(LAST)));
    for (case, scans) in [
        (prepared.holding("agent_reuse_bindings"), 0),
        (prepared.holding("agent_commands"), 1),
        (written, 1),
    ] {
        let outcome = case.run().await;
        assert!(outcome.none());
        assert_eq!(outcome.scans, scans);
        // Only the two fences were raised.
        let writes = outcome.sent.iter().filter(|command| writes(command));
        assert_eq!(writes.count(), 2);
        // The same Agent is still taken when the request asks for a reuse.
        let mut requested = case.clone();
        requested.requested = true;
        let outcome = requested.run().await;
        assert_eq!(outcome.creation().agent.id, case.agent.id);
    }
    assert!(must_be_unused(ReuseMode::Prepared));
    assert!(!must_be_unused(ReuseMode::Requested) && !must_be_unused(ReuseMode::Filled));
    for (mode, used, turned_away) in [
        (ReuseMode::Prepared, true, true),
        (ReuseMode::Prepared, false, false),
        (ReuseMode::Requested, true, false),
        (ReuseMode::Filled, true, false),
    ] {
        assert_eq!(turns_used_away(mode, used), turned_away);
    }
}

#[tokio::test]
async fn a_new_message_settles_a_ready_agent_and_stays_on_its_path() {
    for case in [Case::requested(), Case::starting()] {
        let outcome = case.run().await;
        let ready = case.agent.status == AgentStatus::Ready;
        // The first update of the Agent only holds it.
        let (_, change) = statement(outcome.command("update", "agents", 1));
        let record = change.get_document("$set").unwrap();
        let record = record.get_document("record").unwrap();
        let conversation = record.get_document("conversation").unwrap();
        let message = conversation.get_document("first_message").unwrap();
        assert!(message.get_bool("desktop").unwrap());
        let work = record.get_document("work").unwrap();
        let expected = if ready {
            &case.admission.event_at
        } else {
            &case.agent.work.ready_at
        };
        assert_eq!(work.get_str("ready_at").unwrap(), expected);
        // Only a startup writes the evidence of its first command.
        let bound = outcome
            .commands()
            .contains(&("update", "agent_reuse_bindings"));
        assert_eq!(bound, !ready);
    }
    // An Agent with input keeps its messages and its schedule.
    let case = Case::requested().holding("agent_commands");
    let outcome = case.run().await;
    assert_eq!(outcome.creation().agent, case.agent);
    let commands = outcome.commands();
    assert!(!commands.contains(&("insert", "agent_log")));
    assert!(!commands.contains(&("find", "attach_fixture")));
    assert!(commands.contains(&("insert", "agent_reuse_bindings")));

    for status in [
        AgentStatus::Starting,
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
        AgentStatus::Paused,
        AgentStatus::Stopping,
        AgentStatus::Stopped,
        AgentStatus::Restarting,
        AgentStatus::Deleting,
        AgentStatus::Failed,
        AgentStatus::Deleted,
    ] {
        for keeps in [false, true] {
            let settles = status == AgentStatus::Ready;
            assert_eq!(message_step(status, keeps), MessageStep { settles, keeps });
        }
    }
}

#[tokio::test]
async fn a_filled_place_writes_a_binding_only_with_a_publication() {
    let case = Case::filled();
    let outcome = case.run().await;
    assert!(matches!(
        outcome.receipt,
        Ok(Some(AdmissionReceipt::Existing(_)))
    ));
    assert_eq!(outcome.creation().agent, case.agent);
    // Both fences, and the proof of the log.
    let written: Vec<_> = outcome.sent.iter().filter(|sent| writes(sent)).collect();
    assert_eq!(written.len(), 3);
    assert!(written.iter().all(|command| command.contains_key("update")));

    let mut segments = case.clone();
    segments.agent.conversation.last_seq = 1;
    let outcome = segments.run_on(segmented(&segments.agent, false)).await;
    let Ok(Some(AdmissionReceipt::Reused(receipt))) = &outcome.receipt else {
        panic!("a segmented reuse has a publication")
    };
    let publication = Some(&receipt.recorded.publication);
    let expected = binding_row(&case.admission, &segments.agent, publication).unwrap();
    assert_eq!(outcome.row("agent_reuse_bindings"), &expected);
    assert!(!outcome.commands().contains(&("find", "advance_fixture")));

    for mode in [ReuseMode::Requested, ReuseMode::Prepared] {
        assert!(advances_parents(mode));
        assert!(needs_binding(mode, false) && needs_binding(mode, true));
    }
    assert!(!advances_parents(ReuseMode::Filled));
    assert!(needs_binding(ReuseMode::Filled, true) && !needs_binding(ReuseMode::Filled, false));
}

#[test]
fn a_binding_is_read_back_by_its_own_request() {
    let agent = agent_at(4);
    let mut admission = request();
    admission.first_message = Some(first_message("Reused fixture input."));
    let (_, publication) = published(&agent);
    for publication in [None, Some(&publication)] {
        let row = binding_row(&admission, &agent, publication).unwrap();
        let mut expected = doc! {
            "_id": binding_id(&admission).unwrap(),
            "document_schema_version": if publication.is_some() { 2_i64 } else { 1_i64 },
            "owner": "owner",
            "creation_key": "create-fixture",
            "fingerprint": admission.fingerprint().unwrap(),
            ADMISSION_INPUT: input_evidence(&admission).unwrap(),
            "agent_id": "agt_fixture",
            "sandbox_id": "sbx_lifecycle",
        };
        if let Some(publication) = publication {
            let publication = serialize_to_document(publication).unwrap();
            expected.insert("log_publication", publication);
        }
        assert_eq!(row, expected);
        let found = doc! {"_id": "agt_fixture", "owner": "owner"};
        assert_eq!(bound_query(&admission, &row), Ok(found));
        let mut other = admission.clone();
        other.title = Some("Changed title".into());
        assert_eq!(
            bound_query(&other, &row),
            Err(SandboxStoreError::AgentCreationConflict)
        );
    }
    assert_eq!((binding_version(false), binding_version(true)), (1, 2));
}

#[test]
fn only_a_bound_message_has_a_receipt() {
    let (mut agent, _, command) = onboarding();
    assert_eq!(bound_receipt(&agent), Some(command.receipt));
    let message = agent.conversation.first_message.as_mut().unwrap();
    message.common_binding = None;
    assert_eq!(bound_receipt(&agent), None);
    agent.conversation.first_message = None;
    assert_eq!(bound_receipt(&agent), None);
}

#[test]
fn a_publication_makes_a_reused_receipt() {
    let agent = agent_at(1);
    let creation = AgentCreation {
        worktree: worktree(&agent),
        initial_log: log(&agent, None).remove(0),
        agent,
    };
    let written = recorded(
        &creation.agent,
        "reuse",
        std::slice::from_ref(&creation.initial_log),
    );
    match reuse_receipt(creation.clone(), Some(written.clone())) {
        AdmissionReceipt::Reused(receipt) => {
            assert_eq!(receipt.recorded.publication, written.publication);
            assert_eq!(receipt.creation, creation);
        }
        _ => panic!("a publication belongs to a reuse"),
    }
    match reuse_receipt(creation.clone(), None) {
        AdmissionReceipt::Existing(kept) => assert_eq!(*kept, creation),
        _ => panic!("nothing was published"),
    }
}
