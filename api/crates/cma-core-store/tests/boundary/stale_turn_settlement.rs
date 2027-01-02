use super::played_server::{self, aborted, page, refused, sent, take, uncertain, Server};
use super::{command_row_authority, retained_decisions};
use cma_core_store::agent_commands::records;
use cma_core_store::agent_log_codec::{log_document, log_event, turn::LogEvent};
use cma_core_store::agent_log_segments::TransactionLogError;
use cma_core_store::compared::rules::Compared;
use cma_core_store::conversation_checkpoint_storage::FIELD;
use cma_core_store::stale_turns::evidence::{
    other_controls, Candidate, EvidenceStore, Observation,
};
use cma_core_store::stale_turns::progress::TurnReading;
use cma_core_store::stale_turns::settlement::{rules::*, *};
use cma_core_store::stale_turns::ScanError;
use cma_core_store::work_publication;
use layer2_core::agent_ownership::{Authority, OwnershipToken, PROTOCOL_VERSION};
use layer2_core::ids::{AgentCommandId, AgentId};
use layer2_core::sandbox::{
    agent_io::{
        AdmittedAgentCommand, AgentResponseStatus, CommandClaim, CommandDispatch, CommandWorkState,
    },
    store::{AgentMessageCheckpoint, AgentMessageSnapshot, SandboxStoreError, StaleTurnSettlement},
    Agent, AgentLogEntry, AgentLogKind, AgentMessageAssembly, AgentOperationDelivery,
    AgentOperationIntent, AgentOperationRecord, AgentStatus, AgentUpdateOutcome,
    ExternalApprovalResolution, RuntimeBinding, Sandbox, SandboxStatus, TypedFailure,
};
use layer2_core::{RuntimeCapabilities, RuntimeCapability};
use layer3_adapter::stale_turn::{SealedOutput, StaleTurnSeal, SEAL_VERSION, UNWRITTEN_VERSION};
use layer3_adapter::RuntimeOutputSource;
use mongodb::bson::{doc, serialize_to_bson, DateTime, Document, Timestamp};
use mongodb::{Client, Collection};
use std::cell::Cell;
use std::sync::Mutex;
use std::time::Duration;
use tokio::time::Instant;

const NOW: &str = "2026-09-05T00:40:00Z";
const CONVERSATION: &str = "conversation-1";
const INSTANCE: &str = "replica-1";
const STOP: &str = "command-stop";
const KEY: &str = "turn:agt_fixture:11";
const AT: Timestamp = Timestamp {
    time: 1_794_000_000,
    increment: 1,
};

fn operation(sequence: u64, intent: AgentOperationIntent) -> AgentOperationRecord {
    let mut operation = AgentOperationRecord::new(sequence, 4, 11, intent, NOW.into()).unwrap();
    operation.state = AgentOperationDelivery::WriteConfirmed;
    operation.write_confirmed_at = Some(NOW.into());
    operation
}

/// An Agent that still works on turn 11, whose last event has the sequence 14.
fn agent(stopped: bool) -> Agent {
    let mut agent = retained_decisions::agent();
    agent.status = AgentStatus::Working;
    agent.capabilities = RuntimeCapabilities::new([
        RuntimeCapability::Conversation,
        RuntimeCapability::Interrupt,
    ]);
    agent.conversation.conversation_id = Some(CONVERSATION.into());
    agent.conversation.last_seq = 14;
    agent.conversation.active_turn = Some(11);
    agent.conversation.operation = Some(if stopped {
        operation(13, AgentOperationIntent::Interrupt)
    } else {
        operation(10, AgentOperationIntent::send_message("hello"))
    });
    agent
}

fn checkpoint() -> AgentMessageCheckpoint {
    AgentMessageCheckpoint {
        version: 1,
        update_id: "44444444-4444-4444-8444-444444444444".into(),
        update_fingerprint: "c".repeat(64),
        native_conversation_id: CONVERSATION.into(),
        runtime_generation: 4,
        active_turn: Some(11),
        after_seq: 14,
        assembly: AgentMessageAssembly::default(),
        outcome: AgentUpdateOutcome {
            appended: Vec::new(),
            turn_closed: false,
        },
        output: None,
    }
}

fn sandbox() -> Sandbox {
    let mut sandbox = retained_decisions::sandbox();
    sandbox.status = SandboxStatus::Active;
    sandbox.retired_at = None;
    sandbox.runtime = Some(RuntimeBinding {
        boot_id: Some("e".repeat(32)),
        runtime_id: "agent-sandbox:member:uid".into(),
        runtime_version: "image-v1".into(),
        provision_generation: Some(1),
        bound_at: NOW.into(),
    });
    sandbox
}

fn command() -> AdmittedAgentCommand {
    let mut command = command_row_authority::command();
    command.status = AgentResponseStatus::InProgress;
    command.revision = 2;
    command.work = CommandWorkState {
        dispatch: Some(CommandDispatch {
            claim: CommandClaim {
                agent_id: command.receipt.envelope.agent_id.clone(),
                command_id: command.receipt.envelope.command_id.clone(),
                holder: "worker".into(),
                fence: 1,
            },
            operation_sequence: 10,
            turn_sequence: 11,
            runtime_generation: 4,
            fenced_at: NOW.into(),
            delivery: AgentOperationDelivery::WriteConfirmed,
        }),
        ..CommandWorkState::default()
    };
    command
}

fn token() -> OwnershipToken {
    OwnershipToken {
        agent_id: retained_decisions::agent().id,
        instance_id: INSTANCE.into(),
        epoch: 2,
        protocol: PROTOCOL_VERSION,
    }
}

fn proof(stopped: bool) -> StaleTurnSettlement {
    let snapshot = AgentMessageSnapshot {
        agent: agent(stopped),
        checkpoint: Some(checkpoint()),
    };
    let target = StaleTurnSettlement::target(&snapshot, &sandbox(), &command(), &token()).unwrap();
    let seal = StaleTurnSeal {
        version: SEAL_VERSION,
        prompt_id: target.prompt().as_str().to_owned(),
        target,
        stop_receipt_id: "verified-stop".into(),
        output: SealedOutput::Empty {
            stream_id: "66666666-6666-4666-8666-666666666666".into(),
        },
    };
    let stop = stopped.then(|| AgentCommandId(STOP.into()));
    StaleTurnSettlement::prepare_with_stop(
        snapshot,
        sandbox(),
        command(),
        token(),
        seal,
        NOW.into(),
        stop,
    )
    .unwrap()
}

/// A settlement of a send that the runtime never received.
fn unreceived() -> StaleTurnSettlement {
    let output = RuntimeOutputSource {
        stream_id: "66666666-6666-4666-8666-666666666666".into(),
        cursor: 3,
        native_conversation_id: CONVERSATION.into(),
        payload_sha256: "d".repeat(64),
    };
    let mut snapshot = AgentMessageSnapshot {
        agent: agent(false),
        checkpoint: Some(checkpoint()),
    };
    let operation = snapshot.agent.conversation.operation.as_mut().unwrap();
    operation.state = AgentOperationDelivery::DispatchFenced;
    operation.write_confirmed_at = None;
    snapshot.checkpoint.as_mut().unwrap().output = Some(output.clone());
    let mut command = command();
    command.work.dispatch.as_mut().unwrap().delivery = AgentOperationDelivery::DispatchFenced;
    let target = StaleTurnSettlement::target(&snapshot, &sandbox(), &command, &token()).unwrap();
    let seal = StaleTurnSeal {
        version: UNWRITTEN_VERSION,
        prompt_id: target.prompt().as_str().to_owned(),
        target,
        stop_receipt_id: "verified-stop".into(),
        output: SealedOutput::Through { source: output },
    };
    StaleTurnSettlement::prepare(snapshot, sandbox(), command, token(), seal, NOW.into()).unwrap()
}

/// The event that ends the turn of this proof.
fn terminal(proof: &StaleTurnSettlement) -> AgentLogEntry {
    let mut ends = proof.checkpoint().outcome.appended.iter().filter(|event| {
        matches!(
            event.kind,
            AgentLogKind::TurnFailed { .. } | AgentLogKind::TurnInterrupted { .. }
        )
    });
    let end = ends.next().unwrap().clone();
    assert!(ends.next().is_none());
    end
}

fn one(row: Document) -> Document {
    page(vec![row])
}

fn command_row() -> Document {
    records::document(&command()).unwrap()
}

fn agent_row(agent: &Agent) -> Document {
    doc! {
        "_id": agent.id.as_str(),
        "document_schema_version": 1_i64,
        "record": serialize_to_bson(agent).unwrap(),
        FIELD: serialize_to_bson(&checkpoint()).unwrap(),
    }
}

fn sandbox_row(sandbox: &Sandbox) -> Document {
    doc! {"_id": sandbox.id.as_str(), "record": serialize_to_bson(sandbox).unwrap()}
}

fn event(sequence: i64, kind: &str) -> Document {
    doc! {
        "seq": sequence, "kind": kind, "at": NOW,
        "turn": 11_i64, "origin": "command:command-1",
    }
}

fn unread(turn: u64, command: &str) -> TurnReading {
    let agent = agent(false).id;
    TurnReading::new(&agent, turn, &AgentCommandId(command.into()))
}

/// What a check has read of the turn, up to the first row that it refuses.
fn reading(rows: &[Document]) -> TurnReading {
    let mut reading = unread(11, "command-1");
    let _ = rows.iter().try_for_each(|row| reading.observe(row));
    reading
}

/// What the search for a receipt returns for this row.
fn found_receipt(row: &Document) -> Document {
    let receipt = row.get("stale_turn_publication").cloned();
    receipt.map_or_else(
        Document::new,
        |receipt| doc! {"stale_turn_publication": receipt},
    )
}

fn approval(sequence: i64, kind: &str, id: &str) -> Document {
    let mut row = event(sequence, kind);
    row.insert("approval", id);
    row
}

fn history() -> Vec<Document> {
    vec![
        event(11, "turn_started"),
        approval(12, "approval_requested", "one"),
        approval(13, "approval_resolved", "one"),
        event(14, "agent_message"),
    ]
}

fn budget_row(settled: bool) -> Document {
    doc! {"_id": KEY, "settled": settled}
}

/// The receipt that a settlement of this proof writes.
fn receipt(proof: &StaleTurnSettlement, budget_key: Option<&str>) -> Document {
    let end = terminal(proof);
    doc! {
        "version": 1_i64,
        "proof_sha256": proof.proof_sha256(),
        "terminal_seq": i64::try_from(end.seq).unwrap(),
        "terminal_at": end.appended_at,
        "budget_key": budget_key,
    }
}

fn settled_command(receipt: Document) -> Document {
    let mut row = command_row();
    row.insert("stale_turn_publication", receipt);
    row
}

fn record<T: serde::de::DeserializeOwned>(row: &Document) -> Result<T, SandboxStoreError> {
    let record = row.get("record").cloned().unwrap_or_default();
    mongodb::bson::deserialize_from_bson(record)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

/// The application side of the settlement beside the played server.
struct Fixture {
    client: Client,
    server: Server,
    coordinated: bool,
    instance: Option<&'static str>,
    reading: TurnReading,
    /// What the application did, in its order.
    calls: Mutex<Vec<&'static str>>,
}

static PUBLISHED: Mutex<Vec<(String, &'static str)>> = Mutex::new(Vec::new());

impl Fixture {
    async fn new() -> Self {
        let (client, server) = played_server::start().await;
        Self {
            client,
            server,
            coordinated: true,
            instance: Some(INSTANCE),
            reading: reading(&history()),
            calls: Mutex::default(),
        }
    }

    fn find(&self, collection: &'static str, answer: Document) {
        self.server.lock().unwrap().find(collection, answer);
    }

    /// Prepare every row of one settlement. The first command row answers the search for a receipt.
    fn records(&self, stopped: bool, reserved: bool) {
        self.find("agent_commands", one(found_receipt(&command_row())));
        self.find("agent_commands", one(command_row()));
        self.find("sandboxes", one(sandbox_row(&sandbox())));
        if stopped {
            self.find("agent_commands", one(doc! {"_id": STOP}));
        }
        self.find("agent_commands", page(vec![]));
        self.find("agents", one(agent_row(&agent(stopped))));
        self.find("agent_log", one(doc! {"_id": "agt_fixture:14"}));
        if reserved {
            self.find("model_budget", one(budget_row(false)));
            self.find("model_budget", one(budget_row(true)));
        }
    }

    /// Prepare the three rows that confirm a written settlement.
    fn evidence(&self, receipt: Document, end: &AgentLogEntry, budget: Option<Document>) {
        self.find(
            "agent_commands",
            one(found_receipt(&settled_command(receipt))),
        );
        self.find("agent_log", one(log_document(end).unwrap()));
        self.find("model_budget", budget.map_or_else(|| page(vec![]), one));
    }

    fn collection(&self, name: &str) -> Collection<Document> {
        self.client
            .database(played_server::DATABASE)
            .collection(name)
    }

    /// Settle without the scope of an owner.
    async fn settle_alone(&self, proof: &StaleTurnSettlement) -> Result<(), SandboxStoreError> {
        SettlementStore {
            client: &self.client,
            sandboxes: &self.collection("sandboxes"),
            agents: &self.collection("agents"),
            agent_commands: &self.collection("agent_commands"),
            agent_log: &self.collection("agent_log"),
            model_budget: &self.collection("model_budget"),
            coordinated: self.coordinated,
            instance: self.instance,
            readers: SettlementReaders {
                agent: record,
                sandbox: record,
                requested_stop: |row, _, source, stop| {
                    assert_eq!(*source, command());
                    row.get_str("_id").ok() == Some(stop.as_str())
                },
            },
            reservations: BudgetReservations {
                turn_key: |agent, turn| format!("turn:{}:{turn}", agent.id.as_str()),
                validate: |row, _, turn, settled| {
                    assert_eq!(turn, 11);
                    let same = row.get_bool("settled").ok() == Some(settled);
                    same.then_some(())
                        .ok_or(TransactionLogError::Domain(SandboxStoreError::Conflict))
                },
            },
            writer: self.writer(),
        }
        .settle(proof, &self.reading)
        .await
    }

    fn writer(&self) -> TurnWriter<'_, Self> {
        TurnWriter {
            store: self,
            lock: |fixture, agent, mutation| {
                assert_eq!(*agent, mutation.agent.id);
                Box::pin(async move {
                    fixture.calls.lock().unwrap().push("lock");
                    let guards: WriterGuards<'_> = Box::new(Unlock(fixture));
                    guards
                })
            },
            publish: |fixture, _, _| {
                fixture.calls.lock().unwrap().push("publish");
                Box::pin(async { Ok(()) })
            },
            published: |entries, confirmation| {
                let ends = entries
                    .iter()
                    .map(|entry| (entry.appended_at.clone(), confirmation));
                PUBLISHED.lock().unwrap().extend(ends);
            },
        }
    }

    async fn settle_as(
        &self,
        token: OwnershipToken,
        proof: &StaleTurnSettlement,
    ) -> Result<(), SandboxStoreError> {
        let owner = Authority::new(token, Instant::now() + Duration::from_secs(600));
        owner.run(self.settle_alone(proof)).await.unwrap()
    }

    async fn settle(&self, proof: &StaleTurnSettlement) -> Result<(), SandboxStoreError> {
        self.settle_as(token(), proof).await
    }

    fn calls(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }
}

/// Records when the settlement lets the local writers go.
struct Unlock<'a>(&'a Fixture);

impl Drop for Unlock<'_> {
    fn drop(&mut self) {
        self.0.calls.lock().unwrap().push("unlock");
    }
}

const SEARCH: &str = "find agent_commands";
const READS: [&str; 8] = [
    "aggregate",
    "find agent_commands",
    "find sandboxes",
    "update sandboxes",
    "find agent_commands",
    "find agents",
    "find agent_log",
    "find model_budget",
];

fn unavailable(result: Result<(), SandboxStoreError>, detail: &str) {
    let Err(SandboxStoreError::Unavailable(found)) = result else {
        panic!("unavailable, not {result:?}");
    };
    assert!(found.contains(detail), "{found}");
}

#[tokio::test]
async fn only_the_current_owner_settles() {
    // Each case names the answer and how often the held authority was asked for it.
    let settles = |coordinated, held: Option<(bool, u64)>, instance| {
        let asked = &Cell::new(0);
        let held_token = held.map(|(_, epoch)| OwnershipToken { epoch, ..token() });
        let authority = held.zip(held_token.as_ref()).map(|((live, _), held)| {
            let is_current = move || {
                asked.set(asked.get() + 1);
                live
            };
            (held, is_current)
        });
        let settled = owner_settles(authority, &token(), coordinated, instance);
        (settled, asked.get())
    };
    let epoch = token().epoch;
    for (coordinated, held, instance, expected) in [
        (true, Some((true, epoch)), Some(INSTANCE), (true, 1)),
        // The authority answers before the coordination and the instance refuse.
        (false, Some((true, epoch)), Some(INSTANCE), (false, 1)),
        (true, Some((true, epoch)), None, (false, 1)),
        (true, Some((true, epoch)), Some("two"), (false, 1)),
        (false, Some((false, epoch)), None, (false, 1)),
        (true, Some((false, epoch)), Some(INSTANCE), (false, 1)),
        // Another token is refused before its authority is asked.
        (true, Some((true, epoch + 1)), Some(INSTANCE), (false, 0)),
        (true, None, Some(INSTANCE), (false, 0)),
    ] {
        let found = settles(coordinated, held, instance);
        assert_eq!(found, expected, "{coordinated} {held:?} {instance:?}");
    }

    let proof = proof(false);
    let mut fixture = Fixture::new().await;
    let conflict = Err(SandboxStoreError::Conflict);
    assert_eq!(fixture.settle_alone(&proof).await, conflict);
    let later = OwnershipToken {
        epoch: 3,
        ..token()
    };
    assert_eq!(fixture.settle_as(later, &proof).await, conflict);
    for (coordinated, instance) in [(false, Some(INSTANCE)), (true, None), (true, Some("two"))] {
        fixture.coordinated = coordinated;
        fixture.instance = instance;
        assert_eq!(fixture.settle(&proof).await, conflict);
    }
    assert!(sent(&fixture.server).is_empty() && fixture.calls().is_empty());
}

#[tokio::test]
async fn the_receipt_stands_on_the_settled_command() {
    assert_eq!(settled_revision(2, false), Some(2));
    assert_eq!(settled_revision(2, true), Some(3));
    assert_eq!(settled_revision(u64::MAX, false), Some(u64::MAX));
    assert_eq!(settled_revision(u64::MAX, true), None);
    for (event, failed, stopped) in [
        (LogEvent::TurnFailed(11), true, false),
        (LogEvent::TurnInterrupted(11), false, true),
        (LogEvent::TurnFailed(12), false, false),
        (LogEvent::TurnInterrupted(12), false, false),
        (LogEvent::TurnStarted(11), false, false),
        (LogEvent::TurnCompleted(11), false, false),
        (LogEvent::Stopped, false, false),
        (LogEvent::Deleted, false, false),
        (LogEvent::Other, false, false),
    ] {
        assert_eq!(event_ends_turn(event, 11, false), failed, "{event:?}");
        assert_eq!(event_ends_turn(event, 11, true), stopped, "{event:?}");
    }

    for (stopped, reserved) in [(false, true), (false, false), (true, true)] {
        let proof = proof(stopped);
        let fixture = Fixture::new().await;
        fixture.records(stopped, reserved);
        assert_eq!(fixture.settle(&proof).await, Ok(()));
        assert_eq!(fixture.calls(), ["lock", "publish", "unlock"]);
        let commands = take(&fixture.server);
        let names: Vec<_> = commands
            .iter()
            .map(|command| {
                let (name, value) = command.iter().next().unwrap();
                format!("{name} {}", value.as_str().unwrap_or_default())
            })
            .collect();
        let names: Vec<_> = names.iter().map(|name| name.trim_end()).collect();
        let mut order = [&[SEARCH][..], &READS].concat();
        if stopped {
            order.insert(5, "find agent_commands");
        }
        if reserved {
            order.push("find model_budget");
        }
        order.extend(["update agent_commands", "commitTransaction"]);
        assert_eq!(names, order);

        // The Sandbox is fenced, and the command takes the receipt at its settled revision.
        // The scope adds the guards that it puts on every write to these collections.
        let guarded = |name, filter: Result<Document, TransactionLogError>| {
            work_publication::for_collection(&fixture.collection(name), filter.unwrap()).unwrap()
        };
        let written = |command: &Document| {
            let update = command.get_array("updates").unwrap()[0].as_document();
            let update = update.unwrap();
            let part = |name| update.get_document(name).unwrap().clone();
            (part("q"), part("u"))
        };
        let fence = names.iter().position(|name| *name == "update sandboxes");
        let (filter, change) = written(&commands[fence.unwrap()]);
        let parent = sandbox();
        let fenced = parent_fence_filter(parent.id.as_str(), parent.revision);
        assert_eq!(filter, guarded("sandboxes", fenced));
        assert_eq!(filter.get_i64("revision").unwrap(), 7);
        let maintained = filter.get_document("ledger_maintenance").unwrap();
        assert_eq!(maintained, &doc! {"$exists": false});
        assert_eq!(change, doc! {"$inc": {"stale_turn_parent_fence": 1_i64}});
        let (filter, change) = written(&commands[commands.len() - 2]);
        let revision = if stopped { 3 } else { 2 };
        let settled = command_receipt_filter("command-1", revision);
        assert_eq!(filter, guarded("agent_commands", settled));
        let expected = receipt(&proof, reserved.then_some(KEY));
        assert_eq!(change, doc! {"$set": {"stale_turn_publication": expected}});
        let interrupted = matches!(terminal(&proof).kind, AgentLogKind::TurnInterrupted { .. });
        assert_eq!(interrupted, stopped);
    }
    let published = PUBLISHED.lock().unwrap();
    assert!(published.contains(&(NOW.to_owned(), "committed")));
}

#[test]
fn only_two_events_end_a_stale_turn() {
    assert!(matches!(
        apply_stale_turn(SettlementStep::ActiveTurn(None)),
        SettlementAction::Conflict
    ));
    assert!(matches!(
        apply_stale_turn(SettlementStep::ActiveTurn(Some(11))),
        SettlementAction::LocateTerminal(11)
    ));
    let failure = TypedFailure {
        class: "agent_turn_no_progress".into(),
        detail: "no progress".into(),
    };
    let turn_sequence = 11;
    let failed = AgentLogKind::TurnFailed {
        turn_sequence,
        failure,
    };
    let ends = |event: &AgentLogKind, stop| event_ends_turn(log_event(event), 11, stop);
    assert!(ends(&failed, false) && !ends(&failed, true));
    let interrupted = AgentLogKind::TurnInterrupted { turn_sequence };
    assert!(ends(&interrupted, true) && !ends(&interrupted, false));
    let (end, stop) = (log_event(&failed), log_event(&interrupted));
    assert_eq!(turn_end_position(&[], 11, false), None);
    assert_eq!(turn_end_position(&[stop, stop], 11, false), None);
    assert_eq!(turn_end_position(&[end], 11, false), Some(0));
    assert_eq!(turn_end_position(&[stop, stop, end], 11, false), Some(2));
    assert_eq!(turn_end_position(&[stop, end, end], 11, false), Some(1));
    assert_eq!(turn_end_position(&[end, stop], 11, true), Some(1));

    // Every other event that names a turn, and two that name none.
    for open in [
        AgentLogKind::TurnStarted {
            turn_sequence,
            model: None,
            origin_key: None,
        },
        AgentLogKind::TurnMetadataSet {
            turn_sequence,
            metadata: Default::default(),
        },
        AgentLogKind::TurnCompleted { turn_sequence },
        AgentLogKind::ExternalApprovalRequested {
            approval_id: "one".into(),
            provider: "provider".into(),
            turn_sequence,
            revision: 1,
            waiting_since: NOW.into(),
            deadline_at: NOW.into(),
        },
        AgentLogKind::ExternalApprovalResolved {
            approval_id: "one".into(),
            provider: "provider".into(),
            turn_sequence,
            revision: 1,
            resolution: ExternalApprovalResolution::Expired,
        },
        AgentLogKind::UsageUpdated {
            input_tokens: 1,
            output_tokens: 1,
            context_used: 1,
            context_window: None,
            turn_sequence: Some(turn_sequence),
            turn_input_tokens: 1,
            turn_output_tokens: 1,
        },
        AgentLogKind::ConversationGap { frames: 1 },
        AgentLogKind::Deleted,
    ] {
        assert!(!ends(&open, false) && !ends(&open, true), "{open:?}");
    }
}

/// The filter of the search for another open control.
fn searched_controls(server: &Server) -> Document {
    let commands = take(server);
    let mut searches = commands.iter().filter_map(|command| {
        let filter = command.get_document("filter").ok()?;
        filter.contains_key("status").then(|| filter.clone())
    });
    let search = searches.next().unwrap();
    assert!(searches.next().is_none());
    search
}

#[tokio::test]
async fn only_an_unreceived_send_looks_past_a_stop_that_waits_for_it() {
    let unreceived = unreceived();
    assert!(unreceived.never_received());
    for (proof, looks_past) in [
        (proof(false), false),
        (proof(true), false),
        (unreceived, true),
    ] {
        let stopped = proof.interrupt().is_some();
        let fixture = Fixture::new().await;
        let command = records::document(proof.command()).unwrap();
        fixture.find("agent_commands", one(found_receipt(&command)));
        fixture.find("agent_commands", one(command));
        fixture.find("sandboxes", one(sandbox_row(&sandbox())));
        if stopped {
            fixture.find("agent_commands", one(doc! {"_id": STOP}));
        }
        // Another open control still ends the settlement.
        fixture.find("agent_commands", page(vec![doc! {"found": true}]));
        let result = fixture.settle(&proof).await;
        assert_eq!(result, Err(SandboxStoreError::Conflict));
        let expected = other_controls(
            &proof.snapshot().agent.id,
            proof.interrupt(),
            looks_past.then_some(11),
        );
        assert_eq!(expected.contains_key("$nor"), looks_past);
        assert_eq!(searched_controls(&fixture.server), expected);
    }
}

/// The search for a receipt leaves the message in the database. The comparison reads it whole.
#[tokio::test]
async fn a_settlement_reads_its_message_once() {
    for stopped in [false, true] {
        let fixture = Fixture::new().await;
        fixture.records(stopped, false);
        fixture.settle(&proof(stopped)).await.unwrap();
        let server = fixture.server.lock().unwrap();
        let whole: Vec<bool> = server
            .commands
            .iter()
            .filter(|sent| sent.get_str("find").ok() == Some("agent_commands"))
            .filter(|sent| sent.get_document("filter").ok() == Some(&doc! {"_id": "command-1"}))
            .map(|sent| !sent.contains_key("projection"))
            .collect();
        assert_eq!(whole, [false, true]);
    }
}

#[tokio::test]
async fn an_observation_stops_before_the_next_snapshot_read() {
    let now = DateTime::parse_rfc3339_str("2026-09-05T01:00:00Z").unwrap();
    let candidate = Candidate::from_row(&command_row(), now).unwrap();
    let mut ended = command();
    ended.status = AgentResponseStatus::Completed;
    ended.work = CommandWorkState::default();
    let mut no_conversation = agent(false);
    no_conversation.conversation.conversation_id = None;
    let no_conversation = agent_row(&no_conversation);
    let pending = one(doc! {"found": true});
    let cases = [
        (false, vec![], None, &[][..]),
        (
            true,
            vec![],
            Some("command_unavailable"),
            &["find agent_commands"][..],
        ),
        (
            true,
            vec![("agent_commands", one(records::document(&ended).unwrap()))],
            Some("canonical_result"),
            &["find agent_commands"][..],
        ),
        (
            true,
            vec![("agent_commands", one(command_row()))],
            Some("agent_unavailable"),
            &["find agent_commands", "find agents"][..],
        ),
        (
            true,
            vec![
                ("agent_commands", one(command_row())),
                ("agents", one(no_conversation.clone())),
                ("agent_commands", pending),
            ],
            Some("agent_control_pending"),
            &["find agent_commands", "find agents", "find agent_commands"][..],
        ),
        (
            true,
            vec![
                ("agent_commands", one(command_row())),
                ("agents", one(no_conversation)),
            ],
            Some("identity_changed"),
            &["find agent_commands", "find agents", "find agent_commands"][..],
        ),
        (
            true,
            vec![
                ("agent_commands", one(command_row())),
                ("agents", one(agent_row(&agent(false)))),
            ],
            Some("parent_unavailable"),
            &[
                "find agent_commands",
                "find agents",
                "find agent_commands",
                "find sandboxes",
            ][..],
        ),
    ];
    for (same_reading, answers, hold, commands) in cases {
        let fixture = Fixture::new().await;
        for (collection, response) in answers {
            fixture.find(collection, response);
        }
        let mut snapshot = fixture.client.start_session().snapshot(true).await.unwrap();
        let mut reading = if same_reading {
            candidate.reading()
        } else {
            unread(12, "command-1")
        };
        let observation = EvidenceStore {
            agent_commands: &fixture.collection("agent_commands"),
            agents: &fixture.collection("agents"),
            sandboxes: &fixture.collection("sandboxes"),
            agent_log: &fixture.collection("agent_log"),
            read_agent: record,
            read_sandbox: record,
            matches_requested_stop: |_, _, _, _| {
                panic!("a response without a Stop should not check one")
            },
            target: |_, _, _| panic!("a held observation should not construct a target"),
        }
        .observe(&candidate, now, &mut reading, false, &mut snapshot)
        .await;
        if let Some(expected) = hold {
            assert!(
                matches!(observation, Ok(Observation::Hold(actual)) if actual == expected),
                "{expected}"
            );
        } else {
            assert!(matches!(observation, Err(ScanError::Invalid)));
        }
        assert_eq!(sent(&fixture.server), commands, "{hold:?}");
    }
}

#[tokio::test]
async fn a_changed_record_ends_the_settlement() {
    let open = |stored: u8, has_receipt, is_sealed| {
        source_is_unsettled(SourceCommand {
            command: Compared {
                actual: &stored,
                expected: &1,
                equal: u8::eq,
            },
            has_receipt,
            is_sealed,
        })
    };
    assert!(open(1, false, false));
    for (stored, has_receipt, is_sealed) in [
        (2, false, false),
        (1, true, false),
        (1, false, true),
        (2, true, true),
    ] {
        assert!(!open(stored, has_receipt, is_sealed), "{stored}");
    }

    let stopped = proof(true);
    let mut newer = command();
    newer.revision += 1;
    let newer = records::document(&newer).unwrap();
    let written = settled_command(receipt(&stopped, None));
    let mut sealed = command_row();
    sealed.insert("channel_history_seal", doc! {});
    let mut paused = sandbox();
    paused.revision += 1;
    let mut later = agent(true);
    later.revision += 1;
    let mut unread = agent_row(&agent(true));
    unread.remove(FIELD);
    let changes: [(&'static str, usize, Document); 13] = [
        ("agent_commands", 1, page(vec![])),
        ("agent_commands", 1, one(newer)),
        ("agent_commands", 1, one(written)),
        ("agent_commands", 1, one(sealed)),
        ("sandboxes", 0, page(vec![])),
        ("sandboxes", 0, one(sandbox_row(&paused))),
        ("agent_commands", 2, page(vec![])),
        ("agent_commands", 2, one(doc! {"_id": "another-stop"})),
        ("agent_commands", 3, page(vec![doc! {"found": true}])),
        ("agents", 0, page(vec![])),
        ("agents", 0, one(agent_row(&later))),
        ("agents", 0, one(unread)),
        ("agent_log", 0, page(vec![])),
    ];
    for (number, (collection, place, answer)) in changes.into_iter().enumerate() {
        let fixture = Fixture::new().await;
        fixture.records(true, false);
        {
            let mut server = fixture.server.lock().unwrap();
            server.finds.get_mut(collection).unwrap()[place] = answer;
        }
        let result = fixture.settle(&stopped).await;
        assert_eq!(result, Err(SandboxStoreError::Conflict), "change {number}");
        assert_eq!(sent(&fixture.server).last().unwrap(), "abortTransaction");
        assert_eq!(fixture.calls(), ["lock", "unlock"]);
    }

    // A row that no longer matches its filter ends the settlement too.
    for unmatched in ["sandboxes", "agent_commands"] {
        let fixture = Fixture::new().await;
        fixture.server.lock().unwrap().unmatched = Some(unmatched);
        fixture.records(true, false);
        let result = fixture.settle(&stopped).await;
        assert_eq!(result, Err(SandboxStoreError::Conflict));
        let sent = sent(&fixture.server);
        assert_eq!(
            sent[sent.len() - 2..],
            [format!("update {unmatched}"), "abortTransaction".into()]
        );
    }

    // The budget row has to be open before the writer and settled after it.
    for (before, after, calls) in [
        (budget_row(true), None, &["lock", "unlock"][..]),
        (budget_row(false), None, &["lock", "publish", "unlock"][..]),
        (
            budget_row(false),
            Some(budget_row(false)),
            &["lock", "publish", "unlock"][..],
        ),
    ] {
        let fixture = Fixture::new().await;
        fixture.records(false, false);
        fixture.find("model_budget", one(before));
        if let Some(after) = after {
            fixture.find("model_budget", one(after));
        }
        let result = fixture.settle(&proof(false)).await;
        assert_eq!(result, Err(SandboxStoreError::Conflict));
        assert_eq!(fixture.calls(), calls);
        assert_eq!(sent(&fixture.server).last().unwrap(), "abortTransaction");
    }
}

#[tokio::test]
async fn an_open_approval_or_a_broken_history_holds_the_turn() {
    let with = |place: usize, row: Document| {
        let mut history = history();
        history[place] = row;
        history
    };
    let mut short = history();
    short.pop();
    let mut longer = history();
    longer.push(event(15, "agent_message"));
    let mut readings: Vec<_> = [
        short,
        longer,
        with(0, event(11, "agent_message")),
        with(1, event(13, "agent_message")),
        with(2, approval(13, "approval_resolved", "two")),
        with(2, event(13, "agent_message")),
        with(3, event(14, "turn_completed")),
        with(3, event(14, "conversation_gap")),
        with(3, approval(14, "approval_requested", "two")),
        with(1, event(12, "approval_requested")),
    ]
    .iter()
    .map(|rows| reading(rows))
    .collect();
    readings.push(unread(11, "command-1"));
    // The complete rows of another Agent, another command and another turn.
    let mut others = [
        TurnReading::new(
            &AgentId("agt_other".into()),
            11,
            &AgentCommandId("command-1".into()),
        ),
        unread(11, "command-2"),
        unread(12, "command-1"),
    ];
    for other in &mut others {
        let _ = history().iter().try_for_each(|row| other.observe(row));
    }
    readings.extend(others);
    for (number, reading) in readings.into_iter().enumerate() {
        let mut fixture = Fixture::new().await;
        fixture.reading = reading;
        fixture.records(false, true);
        let result = fixture.settle(&proof(false)).await;
        assert_eq!(result, Err(SandboxStoreError::Conflict), "history {number}");
        assert_eq!(fixture.calls(), ["lock", "unlock"]);
        // Nothing of the settlement was read or written.
        assert_eq!(
            sent(&fixture.server),
            [SEARCH, "aggregate", "abortTransaction"]
        );
    }
}

#[tokio::test]
async fn each_failure_keeps_its_answer() {
    let driver = |transient| ApplyFailure::Driver { transient };
    for (failure, answer) in [
        (ApplyFailure::Refused, ApplyAnswer::Refusal),
        (driver(true), ApplyAnswer::Conflict),
        (driver(false), ApplyAnswer::Unavailable),
    ] {
        assert_eq!(apply_answer(failure), answer);
    }

    let conflict = Err(SandboxStoreError::Conflict);
    let answered = |answer: Document| async move {
        let fixture = Fixture::new().await;
        fixture.records(false, false);
        {
            let mut server = fixture.server.lock().unwrap();
            server.finds.get_mut("sandboxes").unwrap()[0] = answer;
        }
        let result = fixture.settle(&proof(false)).await;
        assert_eq!(sent(&fixture.server).last().unwrap(), "abortTransaction");
        result
    };
    assert_eq!(answered(aborted()).await, conflict);
    unavailable(answered(refused()).await, "refused");
    let corrupt = answered(one(doc! {"_id": "sbx_lifecycle"})).await;
    assert!(matches!(corrupt, Err(SandboxStoreError::Corrupt(_))));

    // An aborted commit is a conflict, a refused one is unavailable.
    for (reply, transient) in [(aborted(), true), (refused(), false)] {
        let fixture = Fixture::new().await;
        fixture.records(false, false);
        fixture.server.lock().unwrap().commits.push_back(reply);
        let result = fixture.settle(&proof(false)).await;
        if transient {
            assert_eq!(result, conflict);
        } else {
            unavailable(result, "refused");
        }
    }
}

#[tokio::test]
async fn a_receipt_counts_only_with_its_evidence() {
    let exact = StoredReceipt {
        version: 1,
        proof: "proof",
        terminal: 15,
        budget_key: Some("key"),
    };
    let same = |receipt| receipt_is_of_this_proof(receipt, "proof", 15, "key");
    assert!(
        same(exact)
            && same(StoredReceipt {
                budget_key: None,
                ..exact
            })
    );
    for other in [
        StoredReceipt {
            version: 2,
            ..exact
        },
        StoredReceipt {
            proof: "other",
            ..exact
        },
        StoredReceipt {
            terminal: 16,
            ..exact
        },
        StoredReceipt {
            terminal: -15,
            ..exact
        },
        StoredReceipt {
            budget_key: Some("other"),
            ..exact
        },
    ] {
        assert!(!same(other), "{other:?}");
    }
    let failed = |detail: &str| AgentLogKind::TurnFailed {
        turn_sequence: 11,
        failure: TypedFailure {
            class: "agent_turn_no_progress".into(),
            detail: detail.into(),
        },
    };
    let expected = failed("no progress");
    let confirms = |agent, sequence, stored: &AgentLogKind, at| {
        let event = StoredEvent {
            agent,
            sequence,
            kind: Compared {
                actual: stored,
                expected: &expected,
                equal: <AgentLogKind as PartialEq>::eq,
            },
            at,
        };
        event_confirms_receipt(event, "agent", 15, NOW)
    };
    assert!(confirms("agent", 15, &expected, NOW));
    assert!(!confirms("other", 15, &expected, NOW));
    assert!(!confirms("agent", 14, &expected, NOW));
    assert!(!confirms("agent", 15, &expected, "later"));
    // The same kind of event with another failure is another event.
    assert!(!confirms("agent", 15, &failed("lost"), NOW));
    let stopped = AgentLogKind::TurnInterrupted { turn_sequence: 11 };
    assert!(!confirms("agent", 15, &stopped, NOW));
    assert_eq!(
        budget_evidence(None::<u8>, None::<u8>),
        BudgetEvidence::Unused
    );
    assert_eq!(budget_evidence(Some(1), Some(2)), BudgetEvidence::Check(2));
    assert_eq!(
        budget_evidence(Some(1), None::<u8>),
        BudgetEvidence::Contradiction
    );
    assert_eq!(
        budget_evidence(None::<u8>, Some(2)),
        BudgetEvidence::Contradiction
    );

    // A receipt with its evidence ends the work before any lock and any transaction.
    let proof = proof(false);
    let end = terminal(&proof);
    let evidence = ["find agent_commands", "find agent_log", "find model_budget"];
    for key in [Some(KEY), None] {
        let fixture = Fixture::new().await;
        fixture.evidence(receipt(&proof, key), &end, key.map(|_| budget_row(true)));
        assert_eq!(fixture.settle(&proof).await, Ok(()));
        assert_eq!(sent(&fixture.server), evidence);
        assert!(fixture.calls().is_empty());
    }

    let mut foreign = receipt(&proof, None);
    foreign.insert("proof_sha256", "f".repeat(64));
    let mut moved = end.clone();
    moved.appended_at = "2026-09-05T00:41:00Z".into();
    let open = Some(budget_row(false));
    let paid = Some(budget_row(true));
    let conflict = Err(SandboxStoreError::Conflict);
    for (receipt, end, budget, detail) in [
        (foreign, &end, None, None),
        (receipt(&proof, Some(KEY)), &end, open, None),
        (
            receipt(&proof, None),
            &moved,
            None,
            Some("no matching terminal event"),
        ),
        (
            receipt(&proof, Some(KEY)),
            &end,
            None,
            Some("no matching budget state"),
        ),
        (
            receipt(&proof, None),
            &end,
            paid,
            Some("no matching budget state"),
        ),
    ] {
        let fixture = Fixture::new().await;
        fixture.evidence(receipt, end, budget);
        let result = fixture.settle(&proof).await;
        match detail {
            Some(detail) => unavailable(result, detail),
            None => assert_eq!(result, conflict),
        }
        assert!(fixture.calls().is_empty());
    }

    // An uncertain commit counts only with the same evidence, read at its time and then once more.
    for (time, written) in [
        (Some(AT), true),
        (Some(AT), false),
        (None, true),
        (None, false),
    ] {
        let fixture = Fixture::new().await;
        fixture.records(false, false);
        {
            let mut server = fixture.server.lock().unwrap();
            server.time = time;
            server.commits = std::iter::repeat_with(uncertain).take(30).collect();
        }
        if written {
            fixture.find("model_budget", page(vec![]));
            fixture.evidence(receipt(&proof, None), &end, None);
        }
        let result = fixture.settle(&proof).await;
        let sent = sent(&fixture.server);
        let after = sent
            .iter()
            .rposition(|name| name == "commitTransaction")
            .unwrap()
            + 1;
        if written {
            assert_eq!(result, Ok(()));
            assert_eq!(sent[after..], evidence);
        } else {
            unavailable(result, "stale-turn commit outcome unconfirmed");
            let searches = if time.is_some() { 2 } else { 1 };
            assert_eq!(sent[after..], vec![SEARCH; searches]);
        }
        assert_eq!(fixture.calls(), ["lock", "publish", "unlock"]);
    }
}

#[test]
fn each_row_is_selected_as_it_was_observed() {
    for (term, path) in [
        (SettlementTerm::Id, "_id"),
        (SettlementTerm::Version, "document_schema_version"),
        (SettlementTerm::Revision, "revision"),
        (SettlementTerm::Absent("sidecar"), "sidecar"),
    ] {
        assert_eq!(term_path(term), path);
    }
    assert_eq!(
        parent_fence_filter("sbx", 7).unwrap(),
        doc! {"_id": "sbx", "document_schema_version": 1_i64, "revision": 7_i64}
    );
    assert_eq!(
        command_receipt_filter("command", 3).unwrap(),
        doc! {
            "_id": "command", "revision": 3_i64,
            "stale_turn_publication": {"$exists": false},
            "channel_history_seal": {"$exists": false},
        }
    );
    for filter in [parent_fence_filter, command_receipt_filter] {
        let refused = filter("id", u64::MAX);
        assert!(matches!(
            refused,
            Err(TransactionLogError::Domain(SandboxStoreError::Conflict))
        ));
    }
}
