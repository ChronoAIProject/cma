//! The replay of an earlier admission, and what an unknown commit must have written.
use super::{
    adoption_store::PeerLog,
    agent_admission::request,
    control_lineage::parents,
    history_log::quarantined,
    mongo_peer::{found, Peer},
    recorded_publication, retained_decisions,
};
use cma_core_store::{
    agent_admission::{
        input_evidence,
        records::{rules::*, *},
        ADMISSION_INPUT,
    },
    agent_admission_errors::{helper_error::HelperError, rules::StepError},
    agent_admission_replay_source::ReplayRead,
    agent_log_codec::log_document,
    agent_log_segments::{
        log_store::agent_database, startup_failure::claim::StartupCommandWitness,
        writer_commit::Recorded, TransactionLogError, PUBLICATIONS,
    },
    guarded::GuardedWriteError,
    sandbox_storage::event_records::event_document,
    workspaces::workspace_document,
    worktrees::worktree_document,
};
use cma_kit_mongo::record_bson;
use futures_util::future::BoxFuture;
use layer2_core::{
    resource_access::ResourceOwner,
    sandbox::{
        store::{AgentAdmission, AgentAdmissionResult, AgentCreation, SandboxStoreError},
        Agent, AgentCreationOrigin, AgentCreationProvenance, AgentLogEntry, AgentLogKind,
        SandboxEvent, SandboxEventKind,
    },
};
use mongodb::{
    bson::{deserialize_from_bson, doc, Bson, Document, Timestamp},
    options::ReadConcern,
    ClientSession,
};
use serde::de::DeserializeOwned;

const NOW: &str = "2026-09-05T00:00:00Z";
/// The reads of an Agent whose replay needs no other evidence.
const PLAIN: [&str; 7] = [
    "agent_reuse_bindings",
    "agents",
    "command_receipt",
    "worktrees",
    "agents",
    "agents",
    "agent_log",
];

fn read<T: DeserializeOwned>(row: &Document) -> Result<T, SandboxStoreError> {
    deserialize_from_bson(row.get("record").cloned().unwrap_or(Bson::Null))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

/// Ask the peer for one piece of evidence, so that its place among the reads is recorded.
async fn asked(
    store: &PeerLog,
    name: &str,
    filter: Document,
    session: &mut ClientSession,
    snapshot: bool,
) -> mongodb::error::Result<Option<Document>> {
    let rows = agent_database(store.logs()).collection::<Document>(name);
    let find = rows.find_one(filter);
    let find = if snapshot {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    };
    find.session(session).await
}

/// The evidence that the application of these tests adds.
pub(super) static EVIDENCE: CreatedEvidence<PeerLog> = CreatedEvidence {
    replay: ReplayEvidence {
        core: PeerLog::core,
        startup_witness,
        require_publication,
        require_command_receipt,
    },
    read_sandbox: read,
    creation_provenance,
};

fn startup_witness<'a>(
    store: &'a PeerLog,
    agent_row: &'a Document,
    agent: &'a Agent,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<StartupCommandWitness, GuardedWriteError>> {
    Box::pin(async move {
        assert_eq!(agent_row.get_str("_id").ok(), Some(agent.id.as_str()));
        let snapshot = session.snapshot_time().is_some();
        let row = asked(store, "startup_witness", doc! {}, session, snapshot).await;
        let row = row
            .map_err(GuardedWriteError::Mongo)?
            .ok_or_else(|| GuardedWriteError::Invalid("no startup command".into()))?;
        Ok(StartupCommandWitness {
            receipt: None,
            hold: row.get_str("hold").ok().map(str::to_owned),
            pending: false,
        })
    })
}

fn require_publication<'a>(
    store: &'a PeerLog,
    replay: BoundReplay<'a>,
    session: &'a mut ClientSession,
    snapshot: bool,
) -> BoxFuture<'a, Result<(), TransactionLogError>> {
    Box::pin(async move {
        let filter = doc! {
            "agent_id": replay.agent.id.as_str(),
            "row": replay.agent_row.get_str("_id").unwrap(),
            "binding": replay.binding.get_str("_id").unwrap(),
            "creation_key": &replay.admission.creation_key,
        };
        let row = asked(store, "publication", filter, session, snapshot).await;
        match row.map_err(TransactionLogError::Driver)? {
            Some(_) => Ok(()),
            None => Err(SandboxStoreError::SequenceConflict.into()),
        }
    })
}

fn require_command_receipt<'a>(
    store: &'a PeerLog,
    agent: &'a Agent,
    session: &'a mut ClientSession,
    snapshot: bool,
) -> BoxFuture<'a, Result<(), SandboxStoreError>> {
    Box::pin(async move {
        let filter = doc! {"agent_id": agent.id.as_str()};
        match asked(store, "command_receipt", filter, session, snapshot).await {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(SandboxStoreError::Duplicate),
            Err(error) => Err(SandboxStoreError::Unavailable(error.to_string())),
        }
    })
}

fn creation_provenance<'a>(
    store: &'a PeerLog,
    agent_id: &'a str,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<Option<AgentCreationProvenance>, SandboxStoreError>> {
    Box::pin(async move {
        let filter = doc! {"_id": agent_id};
        let row = asked(store, "provenance", filter, session, true).await;
        row.map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .as_ref()
            .map(read)
            .transpose()
    })
}

/// What the fixture request created.
pub(super) fn created(admission: &AgentAdmission) -> AgentCreation {
    let mut agent = retained_decisions::agent();
    agent.conversation.last_seq = 1;
    agent.creation_fingerprint = admission.fingerprint().unwrap();
    let initial_log = AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: 1,
        appended_at: NOW.into(),
        kind: AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.worktree_id.clone(),
        },
    };
    AgentCreation {
        agent,
        worktree: parents().0,
        initial_log,
    }
}

/// The rows of one database by their collection.
#[derive(Clone)]
pub(super) struct Rows(pub(super) Vec<(&'static str, Document)>);

impl Rows {
    pub(super) fn of(creation: &AgentCreation) -> Self {
        let id = creation.agent.id.as_str();
        Self(vec![
            (
                "agents",
                doc! {
                    "_id": id, "document_schema_version": 1_i64,
                    "record": record_bson(&creation.agent).unwrap(),
                },
            ),
            ("worktrees", worktree_document(&creation.worktree).unwrap()),
            ("command_receipt", doc! {"_id": id}),
            ("agent_log", log_document(&creation.initial_log).unwrap()),
        ])
    }

    fn row(&mut self, collection: &str) -> &mut Document {
        let row = self.0.iter_mut().find(|(name, _)| *name == collection);
        &mut row.unwrap().1
    }

    pub(super) fn without(&self, collection: &str) -> Self {
        let rows = self.0.iter().filter(|(name, _)| *name != collection);
        Self(rows.cloned().collect())
    }

    /// A peer that answers each find from these rows, by the identity when the filter names one.
    pub(super) async fn peer(self) -> Peer {
        Peer::start(move |command| self.answer(command)).await
    }

    pub(super) fn answer(&self, command: &Document) -> Option<Document> {
        let collection = command.get_str("find").ok()?;
        let filter = command.get_document("filter").unwrap();
        let matching = self.0.iter().filter(|(name, row)| {
            let id = filter.get("_id");
            let key = filter.get("creation_key").zip(row.get("creation_key"));
            *name == collection
                && (id.is_none() || row.get("_id") == id)
                && key.is_none_or(|(asked, stored)| asked == stored)
                && (collection != "agent_log" || whole_log(command) || at_position(filter, row))
        });
        found(command, matching.map(|(_, row)| row.clone()).collect())
    }
}

/// Whether this read asks for every row of an ordinary log.
fn whole_log(command: &Document) -> bool {
    let filter = command.get_document("filter").unwrap();
    command.contains_key("sort") && filter.len() == 1 && filter.contains_key("agent_id")
}

/// Whether a read of the segmented log asks for this row. A probe for a damaged key finds none.
fn at_position(filter: &Document, row: &Document) -> bool {
    let seq = row.get_i64("seq").unwrap();
    match filter.get("seq") {
        Some(Bson::Int64(position)) => *position == seq,
        Some(Bson::Document(range)) => {
            let bound = |name| range.get_i64(name).unwrap();
            (bound("$gte")..=bound("$lte")).contains(&seq)
        }
        _ => false,
    }
}

/// The binding of a reused Agent for this request.
fn binding(admission: &AgentAdmission) -> Document {
    doc! {
        "_id": cma_core_store::agent_admission::binding_id(admission).unwrap(),
        "document_schema_version": 2_i64,
        "log_publication": {"key": "reuse"},
        "owner": "owner",
        "creation_key": "create-fixture",
        "fingerprint": admission.fingerprint().unwrap(),
        "agent_id": "agt_fixture",
    }
}

pub(super) fn collections(commands: &[Document]) -> Vec<&str> {
    let names = commands.iter().map(|command| command.get_str("find"));
    names.map(Result::unwrap).collect()
}

fn reads_at_snapshot(command: &Document) -> bool {
    let concern = command.get_document("readConcern").ok();
    concern.and_then(|concern| concern.get_str("level").ok()) == Some("snapshot")
}

type Loaded = Result<Option<AdmissionReceipt>, HelperError>;

/// Load a replay from these rows and return it with every command that was sent.
async fn load(rows: Rows, admission: &AgentAdmission, read: ReplayRead) -> (Loaded, Vec<Document>) {
    let peer = rows.peer().await;
    let store = PeerLog::new(&peer);
    let snapshot = read != ReplayRead::Transaction;
    let start = peer.client.start_session().snapshot(snapshot);
    let mut session = start.await.unwrap();
    let loaded = load_replay(
        store.logs(),
        &EVIDENCE.replay,
        admission,
        &mut session,
        read,
    )
    .await;
    let commands = peer.sent();
    for command in commands.iter().filter(|sent| sent.contains_key("find")) {
        assert_eq!(reads_at_snapshot(command), snapshot, "{command:?}");
    }
    (loaded, commands)
}

/// The creation of a replay that found one.
fn existing(loaded: Loaded) -> AgentCreation {
    match loaded {
        Ok(Some(AdmissionReceipt::Existing(creation))) => *creation,
        Ok(_) => panic!("the replay found no existing Agent"),
        Err(error) => panic!("{:?}", refusal(Err(error))),
    }
}

fn refusal(loaded: Loaded) -> SandboxStoreError {
    match loaded {
        Err(StepError::Domain(error)) => error,
        Err(StepError::Driver(error)) => panic!("{error}"),
        Ok(_) => panic!("the replay was not refused"),
    }
}

fn corrupt(detail: &str) -> SandboxStoreError {
    SandboxStoreError::Corrupt(detail.into())
}

#[tokio::test]
async fn a_replay_reads_in_the_mode_of_its_caller() {
    let admission = request();
    let creation = created(&admission);
    let rows = Rows::of(&creation);
    for (read, snapshot) in [
        (ReplayRead::Transaction, false),
        (ReplayRead::Snapshot, true),
        (ReplayRead::UncertainSnapshot, true),
    ] {
        assert_eq!(reads_snapshot(read), snapshot);
        let (loaded, commands) = load(rows.clone(), &admission, read).await;
        assert_eq!(existing(loaded), creation);
        assert_eq!(collections(&commands), PLAIN);
        let filter = |index: usize| commands[index].get_document("filter").unwrap();
        let own = binding(&admission);
        assert_eq!(filter(0), &doc! {"_id": own.get_str("_id").unwrap()});
        assert_eq!(
            filter(1),
            &doc! {"owner": "owner", "creation_key": "create-fixture"}
        );
        assert_eq!(filter(3), &doc! {"_id": "wkt_fixture"});
        assert_eq!(filter(4), &doc! {"_id": "agt_fixture"});
        assert_eq!(filter(5), &doc! {"_id": "agt_fixture"});
        assert_eq!(filter(6), &doc! {"agent_id": "agt_fixture"});
    }
    let peer = rows.clone().peer().await;
    let store = PeerLog::new(&peer);
    let mut session = peer.client.start_session().await.unwrap();
    let replay =
        replay_in_transaction(store.logs(), &EVIDENCE.replay, &admission, &mut session).await;
    assert_eq!(existing(replay), creation);
    assert!(!peer.sent().iter().any(reads_at_snapshot));
    let start = peer.client.start_session().snapshot(true);
    let mut session = start.await.unwrap();
    let replay = replay_at_snapshot(store.logs(), &EVIDENCE.replay, &admission, &mut session).await;
    assert_eq!(
        replay,
        Ok(Some(AgentAdmissionResult::Existing(creation.clone())))
    );
    assert!(peer.sent().iter().all(reads_at_snapshot));
}

#[tokio::test]
async fn a_lost_insert_reads_the_winner_at_its_time() {
    let admission = request();
    let creation = created(&admission);
    let peer = Rows::of(&creation).peer().await;
    let store = PeerLog::new(&peer);
    let time = Timestamp {
        time: 4,
        increment: 1,
    };
    let replay = replay_after_duplicate(store.logs(), &EVIDENCE.replay, &admission, time).await;
    assert_eq!(replay, Ok(Some(AgentAdmissionResult::Existing(creation))));
    let commands = peer.sent();
    assert_eq!(collections(&commands), PLAIN);
    for command in commands {
        let concern = command.get_document("readConcern").unwrap();
        assert_eq!(concern.get_timestamp("atClusterTime").ok(), Some(time));
    }
}

#[tokio::test]
async fn a_replay_without_an_answer_is_unavailable() {
    let refused = doc! {"ok": 0, "code": 8_000, "codeName": "Fixture", "errmsg": "no answer"};
    let peer = Peer::start(move |_| Some(refused.clone())).await;
    let store = PeerLog::new(&peer);
    let admission = request();
    let start = peer.client.start_session().snapshot(true);
    let mut session = start.await.unwrap();
    match replay_at_snapshot(store.logs(), &EVIDENCE.replay, &admission, &mut session).await {
        Err(SandboxStoreError::Unavailable(detail)) => assert!(detail.contains("no answer")),
        other => panic!("{other:?}"),
    }
    let mut session = peer.client.start_session().await.unwrap();
    let replay =
        replay_in_transaction(store.logs(), &EVIDENCE.replay, &admission, &mut session).await;
    assert!(matches!(replay, Err(StepError::Driver(_))));
}

#[tokio::test]
async fn only_the_same_request_gets_its_earlier_agent() {
    let admission = request();
    let rows = Rows::of(&created(&admission));
    let read = ReplayRead::Transaction;
    let (loaded, commands) = load(rows.without("agents"), &admission, read).await;
    assert!(matches!(loaded, Ok(None)));
    assert_eq!(collections(&commands), PLAIN[..2]);

    let mut other = admission.clone();
    other.title = Some("other title".into());
    let (loaded, commands) = load(rows.clone(), &other, read).await;
    assert_eq!(refusal(loaded), SandboxStoreError::AgentCreationConflict);
    assert_eq!(collections(&commands), PLAIN);

    let mut other = rows.clone();
    let input = doc! {"purpose": "other"};
    other.row("agents").insert(ADMISSION_INPUT, input);
    let (loaded, commands) = load(other, &admission, read).await;
    assert_eq!(refusal(loaded), SandboxStoreError::AgentCreationConflict);
    assert_eq!(collections(&commands), PLAIN[..2]);

    let mut same = rows.clone();
    let input = input_evidence(&admission).unwrap();
    same.row("agents").insert(ADMISSION_INPUT, input);
    existing(load(same, &admission, read).await.0);
    let (loaded, _) = load(rows.without("command_receipt"), &admission, read).await;
    assert_eq!(refusal(loaded), SandboxStoreError::Duplicate);

    for (fact, answer) in [
        (ReplayFact::Absent { bound: false }, ReplayAnswer::NoReplay),
        (ReplayFact::Absent { bound: true }, ReplayAnswer::Damaged),
        (
            ReplayFact::Keyed { same_request: true },
            ReplayAnswer::Existing,
        ),
        (
            ReplayFact::Keyed {
                same_request: false,
            },
            ReplayAnswer::Conflict,
        ),
    ] {
        assert_eq!(replay_answer(fact), answer);
    }
    for (requested, same_profile, answer) in [
        ("workspace", true, ReplayAnswer::Existing),
        ("other", true, ReplayAnswer::Damaged),
        ("workspace", false, ReplayAnswer::Damaged),
    ] {
        let fact = ReplayFact::Bound {
            workspace: "workspace",
            requested,
            same_profile,
        };
        assert_eq!(replay_answer(fact), answer);
    }
}

#[tokio::test]
async fn a_reused_agent_is_found_through_its_binding() {
    let admission = request();
    let creation = created(&admission);
    let mut rows = Rows::of(&creation);
    rows.0.push(("agent_reuse_bindings", binding(&admission)));
    rows.0.push(("publication", doc! {"_id": "publication"}));
    for read in [ReplayRead::Transaction, ReplayRead::Snapshot] {
        let (loaded, commands) = load(rows.clone(), &admission, read).await;
        assert_eq!(existing(loaded), creation);
        let mut order = PLAIN.to_vec();
        order.insert(2, "publication");
        assert_eq!(collections(&commands), order);
        assert_eq!(
            commands[1].get_document("filter").unwrap(),
            &doc! {"_id": "agt_fixture", "owner": "owner"}
        );
        let own = binding(&admission);
        assert_eq!(
            commands[2].get_document("filter").unwrap(),
            &doc! {
                "agent_id": "agt_fixture", "row": "agt_fixture",
                "binding": own.get_str("_id").unwrap(), "creation_key": "create-fixture",
            }
        );
    }
    let read = ReplayRead::Transaction;
    let (loaded, _) = load(rows.without("publication"), &admission, read).await;
    assert_eq!(refusal(loaded), SandboxStoreError::SequenceConflict);
    let (loaded, _) = load(rows.without("agents"), &admission, read).await;
    let missing = corrupt("Agent reuse binding target is missing");
    assert_eq!(refusal(loaded), missing);

    let mut workspace = admission.clone();
    workspace.workspace_id.0 = "wks_other".into();
    let mut profile = admission.clone();
    profile.profile.revision += 1;
    for other in [workspace, profile] {
        let mut rows = rows.clone();
        *rows.row("agent_reuse_bindings") = binding(&other);
        let (loaded, _) = load(rows, &other, read).await;
        let disagrees = corrupt("Agent reuse binding lineage disagrees");
        assert_eq!(refusal(loaded), disagrees);
    }
}

#[test]
fn a_binding_names_its_agent_only_for_its_request() {
    let admission = request();
    let own = binding(&admission);
    let target = doc! {"_id": "agt_fixture", "owner": "owner"};
    assert_eq!(bound_query(&admission, &own), Ok(target.clone()));
    let mut first = own.clone();
    first.remove("log_publication");
    first.insert("document_schema_version", 1_i64);
    assert_eq!(bound_query(&admission, &first), Ok(target));

    let invalid = Err(corrupt("Agent reuse binding is invalid"));
    let changes: [(&str, Option<Bson>); 8] = [
        ("document_schema_version", None),
        ("document_schema_version", Some(Bson::Int64(1))),
        ("document_schema_version", Some(Bson::Int64(3))),
        ("log_publication", None),
        ("owner", None),
        ("owner", Some("other".into())),
        ("creation_key", None),
        ("creation_key", Some("other".into())),
    ];
    for (field, value) in changes {
        let mut other = own.clone();
        other.remove(field);
        if let Some(value) = value {
            other.insert(field, value);
        }
        // Another identity is reported before the changed request.
        other.insert("fingerprint", "other");
        assert_eq!(bound_query(&admission, &other), invalid, "{field}");
    }
    let mut second = first;
    second.insert("document_schema_version", 2_i64);
    assert_eq!(bound_query(&admission, &second), invalid);

    let mut changed = own.clone();
    changed.insert("fingerprint", "other");
    let mut unnamed = own;
    unnamed.remove("agent_id");
    let refused = Err(SandboxStoreError::AgentCreationConflict);
    assert_eq!(bound_query(&admission, &changed), refused);
    assert_eq!(
        bound_query(&admission, &unnamed),
        Err(corrupt("Agent reuse binding has no Agent"))
    );
    unnamed.remove("fingerprint");
    assert_eq!(bound_query(&admission, &unnamed), refused);
}

#[tokio::test]
async fn a_startup_is_proved_by_its_first_command() {
    let admission = request();
    let creation = created(&admission);
    let read = ReplayRead::Transaction;
    let mut rows = Rows::of(&creation);
    rows.row("agents").insert("startup_command", Bson::Null);
    let (loaded, commands) = load(rows.clone(), &admission, read).await;
    assert_eq!(refusal(loaded), corrupt("no startup command"));
    assert_eq!(collections(&commands).last(), Some(&"startup_witness"));
    rows.0.push(("startup_witness", doc! {"hold": "hold"}));
    let (loaded, commands) = load(rows, &admission, read).await;
    assert_eq!(existing(loaded), creation);
    assert_eq!(collections(&commands)[2], "startup_witness");

    for (kind, refused) in [("start_agent", true), ("stop_agent", false)] {
        let mut rows = Rows::of(&creation);
        rows.row("agents")
            .insert("op_lease", doc! {"op_kind": kind});
        let (loaded, commands) = load(rows, &admission, read).await;
        if refused {
            assert_eq!(refusal(loaded), SandboxStoreError::Conflict);
            assert_eq!(collections(&commands), PLAIN[..2]);
        } else {
            assert_eq!(existing(loaded), creation);
        }
    }
    for (command, operation, proof) in [
        (true, Some("start_agent"), StartupProof::Witness),
        (true, None, StartupProof::Witness),
        (false, Some("start_agent"), StartupProof::Refused),
        (false, Some("stop_agent"), StartupProof::Unneeded),
        (false, None, StartupProof::Unneeded),
    ] {
        assert_eq!(startup_proof(command, operation), proof);
    }
}

#[tokio::test]
async fn the_first_entry_comes_from_the_ordinary_log_without_segments() {
    let admission = request();
    let creation = created(&admission);
    let rows = Rows::of(&creation);
    for (read, marked) in [
        (ReplayRead::Transaction, true),
        (ReplayRead::Snapshot, true),
        (ReplayRead::UncertainSnapshot, false),
    ] {
        let (loaded, commands) = load(rows.clone(), &admission, read).await;
        assert_eq!(existing(loaded).initial_log, creation.initial_log);
        assert!(!quarantined(&commands));
        // Only the proof of an uncertain commit leaves a damaged log as it is.
        let (loaded, commands) = load(rows.without("agent_log"), &admission, read).await;
        assert_eq!(refusal(loaded), SandboxStoreError::SequenceConflict);
        assert_eq!(quarantined(&commands), marked);
    }
    let read = ReplayRead::Transaction;
    let mut silent = creation.agent.clone();
    silent.conversation.last_seq = 0;
    let mut empty = rows.without("agent_log");
    let record = record_bson(&silent).unwrap();
    empty.row("agents").insert("record", record);
    let (loaded, _) = load(empty, &admission, read).await;
    assert_eq!(refusal(loaded), corrupt("agent initial log is missing"));
    // An unknown log format is refused, and the ordinary log is not scanned for it.
    let mut unknown = rows;
    unknown.row("agents").insert("agent_log_format", "unknown");
    let (loaded, commands) = load(unknown, &admission, read).await;
    assert!(matches!(refusal(loaded), SandboxStoreError::Corrupt(_)));
    assert_eq!(collections(&commands), PLAIN[..5]);
}

#[test]
fn a_creation_needs_its_worktree_and_its_first_entry() {
    let creation = created(&request());
    let row = worktree_document(&creation.worktree).unwrap();
    let agent = || creation.agent.clone();
    let entry = || Some(creation.initial_log.clone());
    assert_eq!(
        assemble_creation(agent(), Some(row.clone()), entry()),
        Ok(creation.clone())
    );
    let no_worktree = Err(corrupt("agent worktree is missing"));
    assert_eq!(assemble_creation(agent(), None, entry()), no_worktree);
    assert_eq!(assemble_creation(agent(), None, None), no_worktree);
    assert_eq!(
        assemble_creation(agent(), Some(row), None),
        Err(corrupt("agent initial log is missing"))
    );
    assert!(assemble_creation(agent(), Some(doc! {}), entry()).is_err());
}

fn event(seq: u64) -> SandboxEvent {
    let sandbox = retained_decisions::sandbox();
    SandboxEvent {
        sandbox_id: sandbox.id,
        seq,
        appended_at: NOW.into(),
        kind: SandboxEventKind::WorkspaceCreated {
            workspace_id: parents().1.id,
        },
    }
}

/// The receipt of a new Agent, with the event of a revived Sandbox on demand.
pub(super) fn receipt(revived: bool) -> CreatedReceipt {
    let creation = created(&request());
    let sandbox = retained_decisions::sandbox();
    let agent = &creation.agent;
    let provenance = AgentCreationProvenance {
        schema_version: 1,
        agent_id: agent.id.clone(),
        agent_created_at: agent.created_at.clone(),
        sandbox_id: sandbox.id.clone(),
        sandbox_created_at: sandbox.created_at.clone(),
        workspace_id: agent.workspace_id.clone(),
        worktree_id: agent.worktree_id.clone(),
        owner: ResourceOwner::Person {
            subject: agent.owner.clone(),
        },
        creation_origin: AgentCreationOrigin::Manual,
        created_by: None,
        provisioning_origin: agent.origin.clone(),
        creation_fingerprint: agent.creation_fingerprint.clone(),
    };
    CreatedReceipt {
        creation,
        startup_command: None,
        startup_hold: Some("hold".into()),
        provenance,
        workspace: parents().1,
        sandbox,
        revival_event: revived.then(|| event(3)),
        worktree_event: event(4),
        agent_event: event(5),
    }
}

/// Everything that this admission wrote.
pub(super) fn written(receipt: &CreatedReceipt) -> Rows {
    let mut rows = Rows::of(&receipt.creation);
    let sandbox = &receipt.sandbox;
    let provenance = &receipt.provenance;
    rows.0.extend([
        (
            "workspaces",
            workspace_document(&receipt.workspace).unwrap(),
        ),
        (
            "sandboxes",
            doc! {"_id": sandbox.id.as_str(), "record": record_bson(sandbox).unwrap()},
        ),
        ("startup_witness", doc! {"hold": "hold"}),
        (
            "provenance",
            doc! {"_id": "agt_fixture", "record": record_bson(provenance).unwrap()},
        ),
    ]);
    let events = [&receipt.worktree_event, &receipt.agent_event];
    for event in events.into_iter().chain(&receipt.revival_event) {
        rows.0
            .push(("sandbox_events", event_document(event).unwrap()));
    }
    rows
}

async fn confirmed(rows: Rows, receipt: &CreatedReceipt) -> Result<bool, SandboxStoreError> {
    let peer = rows.peer().await;
    reconcile_created(
        PeerLog::new(&peer).logs(),
        &EVIDENCE,
        receipt,
        None::<Timestamp>,
    )
    .await
}

#[tokio::test]
async fn an_unknown_admission_reads_every_record_that_it_wrote() {
    let time = Timestamp {
        time: 4,
        increment: 1,
    };
    for (revived, at) in [(false, None), (true, Some(time))] {
        let receipt = receipt(revived);
        let peer = written(&receipt).peer().await;
        let store = PeerLog::new(&peer);
        assert_eq!(
            reconcile_created(store.logs(), &EVIDENCE, &receipt, at).await,
            Ok(true)
        );
        let commands = peer.sent();
        let mut order = vec![
            "workspaces",
            "sandboxes",
            "worktrees",
            "agents",
            "command_receipt",
            "startup_witness",
            "provenance",
            "agents",
            "agents",
            "agent_log",
            "sandbox_events",
            "sandbox_events",
        ];
        order.extend(revived.then_some("sandbox_events"));
        assert_eq!(collections(&commands), order);
        let id = |index: usize| commands[index].get_document("filter").unwrap();
        for (index, own) in ["wks_fixture", "sbx_lifecycle", "wkt_fixture", "agt_fixture"]
            .into_iter()
            .enumerate()
        {
            assert_eq!(id(index), &doc! {"_id": own});
        }
        assert_eq!(id(9), &doc! {"agent_id": "agt_fixture"});
        for (index, seq) in [(10, 4), (11, 5), (12, 3)]
            .into_iter()
            .take(order.len() - 10)
        {
            let own = format!("sbx_lifecycle:{seq:020}");
            assert_eq!(id(index), &doc! {"_id": own});
        }
        for (index, command) in commands.iter().enumerate() {
            // The startup reader sees a snapshot time only after the first answer has set one.
            assert!(reads_at_snapshot(command) || order[index] == "startup_witness");
        }
        if at.is_some() {
            let concern = commands[0].get_document("readConcern").unwrap();
            assert_eq!(concern.get_timestamp("atClusterTime").ok(), Some(time));
        }
    }
}

#[tokio::test]
async fn an_unknown_admission_stands_only_complete() {
    let receipt = receipt(true);
    let rows = written(&receipt);
    for missing in [
        "workspaces",
        "sandboxes",
        "worktrees",
        "agents",
        "provenance",
        "sandbox_events",
    ] {
        let answer = confirmed(rows.without(missing), &receipt).await;
        assert_eq!(answer, Ok(false), "{missing}");
    }
    // A log without its first entry proves nothing, and the readback does not mark it.
    let answer = confirmed(rows.without("agent_log"), &receipt).await;
    assert_eq!(answer, Err(SandboxStoreError::SequenceConflict));
    for seq in [3, 4, 5] {
        let mut rows = rows.clone();
        rows.0
            .retain(|(_, row)| row.get_i64("seq").ok() != Some(seq));
        assert_eq!(confirmed(rows.clone(), &receipt).await, Ok(false));
        let mut other = event(seq as u64);
        other.appended_at = "2026-09-05T00:00:09Z".into();
        rows.0
            .push(("sandbox_events", event_document(&other).unwrap()));
        let answer = confirmed(rows, &receipt).await;
        assert_eq!(answer, Err(SandboxStoreError::SequenceConflict));
    }
    let mut hold = rows.clone();
    hold.row("startup_witness").insert("hold", "other");
    assert_eq!(confirmed(hold, &receipt).await, Ok(false));
    let mut provenance = receipt.provenance.clone();
    provenance.creation_fingerprint = "other".into();
    let mut other = rows.clone();
    let record = record_bson(&provenance).unwrap();
    other.row("provenance").insert("record", record);
    assert_eq!(
        confirmed(other, &receipt).await,
        Err(SandboxStoreError::SequenceConflict)
    );
    let mut sandbox = receipt.sandbox.clone();
    sandbox.revision += 1;
    let mut other = rows;
    let record = record_bson(&sandbox).unwrap();
    other.row("sandboxes").insert("record", record);
    assert_eq!(confirmed(other, &receipt).await, Ok(false));

    let complete = CreatedAgreement {
        workspace: true,
        sandbox: true,
        worktree: true,
        agent: true,
        startup: Some((true, true)),
        provenance: true,
        initial_log: true,
        worktree_event: true,
        agent_event: true,
        revival: Some(true),
    };
    assert!(created_receipt_stands(complete));
    assert!(created_receipt_stands(CreatedAgreement {
        revival: None,
        ..complete
    }));
    let changes: [fn(&mut CreatedAgreement); 12] = [
        |stored| stored.workspace = false,
        |stored| stored.sandbox = false,
        |stored| stored.worktree = false,
        |stored| stored.agent = false,
        |stored| stored.startup = None,
        |stored| stored.startup = Some((false, true)),
        |stored| stored.startup = Some((true, false)),
        |stored| stored.provenance = false,
        |stored| stored.initial_log = false,
        |stored| stored.worktree_event = false,
        |stored| stored.agent_event = false,
        |stored| stored.revival = Some(false),
    ];
    for change in changes {
        let mut stored = complete;
        change(&mut stored);
        assert!(!created_receipt_stands(stored), "{stored:?}");
    }
}

#[test]
fn every_receipt_reports_its_own_creation() {
    let creation = |id: &str| {
        let mut creation = created(&request());
        creation.agent.id.0 = id.into();
        creation
    };
    let mut new = receipt(false);
    new.creation = creation("agt_new");
    let receipts = [
        (
            AdmissionReceipt::Created(Box::new(new)),
            "created",
            "agt_new",
        ),
        (
            AdmissionReceipt::Existing(Box::new(creation("agt_old"))),
            "existing",
            "agt_old",
        ),
        (
            AdmissionReceipt::Reused(Box::new(ReusedReceipt {
                creation: creation("agt_reused"),
                recorded: recorded_publication::recorded(
                    &creation("agt_reused").agent,
                    "reuse",
                    &[],
                ),
            })),
            "existing",
            "agt_reused",
        ),
    ];
    for (receipt, category, id) in receipts {
        // A new receipt does not compile here until this table names it.
        match &receipt {
            AdmissionReceipt::Created(_)
            | AdmissionReceipt::Existing(_)
            | AdmissionReceipt::Reused(_) => {}
        }
        let (named, creation) = match receipt.result() {
            AgentAdmissionResult::Created(creation) => ("created", creation),
            AgentAdmissionResult::Existing(creation) => ("existing", creation),
        };
        assert_eq!((named, creation.agent.id.as_str()), (category, id));
    }
}

pub(super) fn unknown(outcome: &str) -> SandboxStoreError {
    let detail = format!("{outcome} outcome remains unknown; retain the original admission");
    SandboxStoreError::Unavailable(detail)
}

fn read_at(commands: &[Document], time: Timestamp) -> bool {
    commands.iter().all(|command| {
        let concern = command.get_document("readConcern").unwrap();
        concern.get_timestamp("atClusterTime").ok() == Some(time)
    })
}

#[tokio::test]
async fn an_existing_agent_is_confirmed_only_exactly() {
    let time = Timestamp {
        time: 4,
        increment: 1,
    };
    let admission = request();
    let creation = created(&admission);
    let rows = Rows::of(&creation);
    let mut other = creation.clone();
    other.agent.revision += 1;
    let unresolved = || Err(unknown("existing Agent admission"));
    let confirmed = Ok(AgentAdmissionResult::Existing(creation.clone()));
    for (rows, expected, answer) in [
        (rows.clone(), &creation, confirmed),
        (rows.clone(), &other, Err(SandboxStoreError::Conflict)),
        (rows.without("agents"), &creation, unresolved()),
    ] {
        let peer = rows.peer().await;
        let read = |at| {
            let store = PeerLog::new(&peer);
            existing_admission_reader(
                (store, PeerLog::logs),
                &EVIDENCE.replay,
                admission.clone(),
                expected.clone(),
                at,
            )
        };
        assert_eq!(read(None).err(), unresolved().err());
        assert!(peer.sent().is_empty());
        assert_eq!(read(Some(time)).ok().unwrap().await, answer);
        let commands = peer.sent();
        assert!(!commands.is_empty() && read_at(&commands, time));
    }
}

/// The rows of an Agent that this publication took over, with its segmented log.
pub(super) fn reused(creation: &AgentCreation) -> (Recorded, Rows) {
    let record = recorded_publication::recorded(&creation.agent, "reuse", &[]);
    let mut rows = Rows::of(creation).without("agents").without("agent_log");
    let agent = recorded_publication::agent_row(&creation.agent);
    rows.0.push(("agents", agent));
    rows.0.extend(recorded_publication::stored(&record));
    (record, rows)
}

#[tokio::test]
async fn a_reuse_is_confirmed_only_with_its_publication() {
    let time = Timestamp {
        time: 4,
        increment: 1,
    };
    let admission = request();
    let creation = created(&admission);
    let (record, rows) = reused(&creation);
    // The replay looks for the key of the admission and finds another Agent.
    let mut replaced = rows.clone();
    replaced.row("agents").insert("creation_key", "another");
    let changes: [fn(&mut AgentCreation); 3] = [
        |other| other.agent.id.0 = "agt_other".into(),
        |other| other.worktree.id.0 = "wkt_other".into(),
        |other| other.initial_log.seq = 2,
    ];
    // A later change of the Agent itself does not undo its reuse.
    let mut later = creation.clone();
    later.agent.revision += 1;
    let unresolved = || Err(unknown("Agent reuse publication"));
    let mut cases = vec![
        (rows.clone(), creation.clone(), Ok(creation.clone())),
        (rows.clone(), later.clone(), Ok(later)),
        (rows.without(PUBLICATIONS), creation.clone(), unresolved()),
        (replaced, creation.clone(), unresolved()),
    ];
    for change in changes {
        let mut other = creation.clone();
        change(&mut other);
        cases.push((rows.clone(), other, Err(SandboxStoreError::Conflict)));
    }
    for (rows, selected, answer) in cases {
        let published = rows.0.iter().any(|(name, _)| *name == PUBLICATIONS);
        let peer = rows.peer().await;
        let read = |at| {
            let receipt = Box::new(ReusedReceipt {
                creation: selected.clone(),
                recorded: record.clone(),
            });
            reused_admission_reader(
                (PeerLog::new(&peer), PeerLog::logs),
                &EVIDENCE.replay,
                admission.clone(),
                receipt,
                at,
            )
        };
        assert_eq!(read(None).err(), unresolved().err());
        assert!(peer.sent().is_empty());
        let answer = answer.map(AgentAdmissionResult::Existing);
        assert_eq!(read(Some(time)).ok().unwrap().await, answer);
        let commands = peer.sent();
        assert!(read_at(&commands, time));
        assert_eq!(collections(&commands)[0], PUBLICATIONS);
        // Without its publication the admission is not replayed at all.
        assert_eq!(commands.len() > 1, published);
    }
    let fact = |recorded, same_entry| ReadbackFact::Reused {
        recorded,
        agent: ("agent", "agent"),
        worktree: ("worktree", "worktree"),
        same_entry,
    };
    for (fact, answer) in [
        (fact(true, true), ReadbackAnswer::Confirmed),
        (fact(true, false), ReadbackAnswer::Other),
        (fact(false, true), ReadbackAnswer::Unresolved),
        (fact(false, false), ReadbackAnswer::Unresolved),
        (ReadbackFact::Missing, ReadbackAnswer::Unresolved),
        (
            ReadbackFact::Existing { same: true },
            ReadbackAnswer::Confirmed,
        ),
        (
            ReadbackFact::Existing { same: false },
            ReadbackAnswer::Other,
        ),
    ] {
        assert_eq!(admission_readback(fact), answer);
    }
}
