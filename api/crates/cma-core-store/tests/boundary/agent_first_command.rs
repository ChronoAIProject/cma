//! The first command of an admitted Agent: its path, reservation, evidence and release.
use super::{
    admission_records::Rows,
    adoption_store::refusal,
    adoption_witness::starting,
    agent_admission::{first_message, request},
    command_row_authority,
    mongo_peer::Peer,
    retained_decisions,
};
use cma_core_store::{
    agent_admission::{
        command_ids_at,
        first_command::{rules::*, *},
        input_evidence,
        rules::PromptPurpose,
        ADMISSION_INPUT,
    },
    agent_admission_errors::ApplyError,
    agent_commands::{records, ApplyError as CommandApplyError},
    create_rollback::startup_operation_id,
    guarded::GuardedWriteError,
};
use cma_kit_mongo::record_bson;
use layer2_core::{
    admission::AdmissionCause,
    ids::LaunchId,
    resource_access::{
        ResourceAccessStoreError, ResourceActor, ResourceOwner, ResourcePolicyFence,
        ResourcePolicyRecord,
    },
    sandbox::{
        agent_io::{
            AdmissionReceipt, AdmittedAgentCommand, AgentCommand, AgentSourceKind,
            CommandLedgerError, CommandReservation, CommandReservationResult,
            TriggerFirstMessageBinding,
        },
        lifecycle::ActiveOpLease,
        store::{AgentAdmission, SandboxStoreError},
        Agent, AgentOrigin, AgentStatus, FirstMessagePurpose,
    },
    DeterministicKeyTree, SubjectId,
};
use mongodb::{
    bson::{deserialize_from_document, doc, Bson, Document},
    Collection,
};
use std::sync::Mutex;

const TEXT: &str = "Original fixture input.";
const OPERATION: &str = "operation";

pub(super) fn human(subject: &str) -> ResourceActor {
    ResourceActor::Human {
        subject: SubjectId::new(subject),
    }
}

/// A request with a first message.
pub(super) fn asked(origin: AgentOrigin, creator: Option<ResourceActor>) -> AgentAdmission {
    let mut admission = request();
    admission.first_message = Some(first_message(TEXT));
    (admission.origin, admission.created_by) = (origin, creator);
    admission
}

fn lifecycle() -> AgentOrigin {
    AgentOrigin::Lifecycle {
        operation_id: "revive".into(),
    }
}

pub(super) fn trigger() -> AgentOrigin {
    AgentOrigin::Trigger {
        trigger_id: "trigger".into(),
        launch_id: "launch".into(),
    }
}

#[test]
fn every_origin_has_its_name() {
    let profile = AgentOrigin::WorkspaceProfile { index: 1 };
    for (origin, name) in [
        (trigger(), RequestOrigin::Trigger),
        (lifecycle(), RequestOrigin::Lifecycle),
        (AgentOrigin::Manual, RequestOrigin::Other),
        (profile, RequestOrigin::Other),
    ] {
        assert_eq!(request_origin(&origin), name);
    }
}

#[test]
fn every_request_takes_its_own_path() {
    let unattributed = Err(SandboxStoreError::FirstMessageAttributionInvalid);
    for (admission, path) in [
        (asked(trigger(), None), Ok(AdmissionPath::Trigger)),
        (
            asked(AgentOrigin::Manual, None),
            Ok(AdmissionPath::NonLifecycle),
        ),
        (
            asked(lifecycle(), Some(human("owner"))),
            Ok(AdmissionPath::Onboarding),
        ),
        (
            asked(lifecycle(), Some(human("other"))),
            unattributed.clone(),
        ),
        (asked(lifecycle(), None), unattributed),
    ] {
        assert_eq!(AdmissionPath::classify(&admission), path);
        let mut silent = admission;
        silent.first_message = None;
        assert_eq!(
            AdmissionPath::classify(&silent),
            Ok(AdmissionPath::NoFirstMessage)
        );
    }
    assert!(AdmissionPath::Trigger.attaches() && AdmissionPath::Onboarding.attaches());
    assert!(!AdmissionPath::NoFirstMessage.attaches() && !AdmissionPath::NonLifecycle.attaches());
    assert!(is_exactly(Some("owner"), "owner"));
    assert!(!is_exactly(Some("owner "), "owner") && !is_exactly(None, "owner"));
}

/// The four collections of the evidence in the database of one peer.
pub(super) struct Evidence {
    agents: Collection<Document>,
    commands: Collection<Document>,
    reuse_bindings: Collection<Document>,
    model_budget: Collection<Document>,
}

impl Evidence {
    pub(super) fn new(peer: &Peer) -> Self {
        let database = peer.client.database("peer_fixture");
        Self {
            agents: database.collection("agents"),
            commands: database.collection("agent_commands"),
            reuse_bindings: database.collection("agent_reuse_bindings"),
            model_budget: database.collection("model_budget"),
        }
    }

    pub(super) fn rows(&self) -> EvidenceRows<'_> {
        EvidenceRows {
            agents: &self.agents,
            commands: &self.commands,
            reuse_bindings: &self.reuse_bindings,
            model_budget: &self.model_budget,
        }
    }
}

pub(super) fn lease(kind: &str, fence: i64) -> Document {
    doc! {
        "op_id": OPERATION, "op_kind": kind, "op_fence": fence, "owner_member": "worker",
        "lease_until_ms": 0_i64, "deadline_at_ms": 200_i64, "phase": "executing",
    }
}

/// The row of the starting Agent with this operation.
fn agent_row(agent: &Agent, lease: impl Into<Bson>) -> Document {
    doc! {"_id": agent.id.as_str(), "status": "starting", "op_lease": lease}
}

pub(super) async fn peer(rows: Vec<(&'static str, Document)>) -> Peer {
    let rows = Rows(rows);
    Peer::start(move |command| rows.answer(command)).await
}

/// The collections that these commands read.
pub(super) fn finds(commands: &[Document]) -> Vec<&str> {
    let finds = commands
        .iter()
        .filter_map(|command| command.get_str("find").ok());
    finds.collect()
}

#[tokio::test]
async fn a_startup_is_read_only_for_a_starting_agent() {
    let agent = starting();
    for (row, expected) in [
        (Some(lease("start_agent", 3).into()), Ok(3)),
        (Some(lease("restart_agent", 3).into()), Err("conflict")),
        (None, Err("conflict")),
        (Some(Bson::Null), Err("corrupt")),
        (Some(doc! {"op_id": OPERATION}.into()), Err("corrupt")),
    ] {
        let rows = row.map(|lease: Bson| ("agents", agent_row(&agent, lease)));
        let peer = peer(rows.into_iter().collect()).await;
        let evidence = Evidence::new(&peer);
        let mut session = peer.client.start_session().await.unwrap();
        let read = startup_lease(&evidence.agents, &agent, &mut session).await;
        let read = read.map(|lease| lease.unwrap().op_fence).map_err(refusal);
        assert_eq!(read, expected);
        let sent = peer.sent();
        assert_eq!(finds(&sent), ["agents"]);
        let filter = doc! {"_id": agent.id.as_str(), "status": "starting"};
        assert_eq!(sent[0].get_document("filter").unwrap(), &filter);
        assert_eq!(
            sent[0].get_document("projection").unwrap(),
            &doc! {"op_lease": 1}
        );

        let mut ready = agent.clone();
        ready.status = AgentStatus::Ready;
        let read = startup_lease(&evidence.agents, &ready, &mut session).await;
        assert!(read.is_ok_and(|lease| lease.is_none()));
        assert!(peer.sent().is_empty());
    }
}

/// The application's reservations, which keep what they were asked for.
#[derive(Default)]
struct Reservations(Mutex<Vec<(&'static str, CommandReservation, AdmissionCause)>>);

pub(super) fn read_policy(
    row: &Document,
) -> Result<ResourcePolicyRecord, ResourceAccessStoreError> {
    let sandbox = retained_decisions::sandbox();
    Ok(ResourcePolicyRecord {
        sandbox_id: sandbox.id,
        sandbox_created_at: sandbox.created_at,
        owner: ResourceOwner::Person {
            subject: SubjectId::new("policy owner"),
        },
        organization_evidence: None,
        revision: row
            .get_i64("revision")
            .map_err(|_| ResourceAccessStoreError::Corrupt)? as u64,
    })
}

async fn reserved(
    agent: &Agent,
    admission: &AgentAdmission,
    rows: Vec<(&'static str, Document)>,
) -> (
    Result<AdmissionReceipt, ApplyError>,
    Vec<(&'static str, CommandReservation, AdmissionCause)>,
) {
    let peer = peer(rows).await;
    let store = Reservations::default();
    let evidence = Evidence::new(&peer);
    let policies = peer
        .client
        .database("peer_fixture")
        .collection("resource_policies");
    let work = ReservationWork {
        store: &store,
        agents: &evidence.agents,
        policies: &policies,
        read_policy,
        reserve_startup: |store: &Reservations, request, cause, _| {
            let asked = ("startup", request.clone(), cause);
            store.0.lock().unwrap().push(asked);
            Box::pin(async { Ok(new_command()) })
        },
        reserve: |store: &Reservations, request, cause, _| {
            store
                .0
                .lock()
                .unwrap()
                .push(("now", request.clone(), cause));
            Box::pin(async { Ok(new_command()) })
        },
    };
    let mut session = peer.client.start_session().await.unwrap();
    let sandbox = retained_decisions::sandbox();
    let receipt = reserve(work, admission, agent, &sandbox, &mut session).await;
    (receipt, store.0.into_inner().unwrap())
}

pub(super) fn new_command() -> CommandReservationResult {
    CommandReservationResult::Created(Box::new(command_row_authority::command()))
}

#[tokio::test]
async fn a_startup_reserves_under_its_own_operation() {
    let agent = starting();
    let mut ready = agent.clone();
    ready.status = AgentStatus::Ready;
    let admission = asked(AgentOrigin::Manual, None);
    let policy = |revision: Bson| {
        let id = retained_decisions::sandbox().id;
        (
            "resource_policies",
            doc! {"_id": id.as_str(), "revision": revision},
        )
    };
    let running = ("agents", agent_row(&agent, lease("start_agent", 3)));
    let own = startup_operation_id(&admission.origin, &admission.owner, &admission.creation_key);
    for (agent, rows, how, operation, fence, revision) in [
        (&agent, vec![running.clone()], "startup", OPERATION, 3, None),
        (
            &agent,
            vec![running.clone(), policy(Bson::Int64(7))],
            "startup",
            OPERATION,
            3,
            Some(7),
        ),
        (&ready, vec![], "now", own.as_str(), 1, None),
    ] {
        let (receipt, asked) = reserved(agent, &admission, rows).await;
        assert_eq!(
            receipt.ok().unwrap(),
            command_row_authority::command().receipt
        );
        let [(reservation, request, cause)] = &asked[..] else {
            panic!("one reservation");
        };
        assert_eq!((*reservation, *cause), (how, admission.admission_cause()));
        let (command, response) = command_ids_at(operation, fence, agent);
        let envelope = &request.envelope;
        assert_eq!(envelope.command_id, command);
        assert_eq!(request.response_id, Some(response));
        assert_eq!(envelope.source.reference, operation);
        assert_eq!(envelope.source.kind, AgentSourceKind::Api);
        assert_eq!(envelope.correlation_id, operation);
        assert_eq!(envelope.command, AgentCommand::message(TEXT));
        assert_eq!(envelope.actor, human("owner"));
        assert_eq!(request.policy.policy_revision, revision.unwrap_or(0));
        assert_eq!(
            envelope.authorization.policy_revision,
            revision.unwrap_or(1)
        );
        assert_eq!(
            envelope.authorization.authority_id,
            format!("agent-startup:{operation}")
        );
        let owner = if revision.is_some() {
            "policy owner"
        } else {
            "owner"
        };
        let owner = ResourceOwner::Person {
            subject: SubjectId::new(owner),
        };
        assert_eq!(envelope.owner, owner);
        assert_eq!(request.expected_agent_revision, agent.revision);
        assert_eq!(request.admitted_at, admission.event_at);
    }
    let foreign = asked(AgentOrigin::Manual, Some(human("other")));
    let (receipt, requests) = reserved(&agent, &foreign, vec![running.clone()]).await;
    assert!(matches!(
        receipt,
        Err(ApplyError::Domain(
            SandboxStoreError::FirstMessageAttributionInvalid
        ))
    ));
    assert!(requests.is_empty());
    let damaged = vec![running, policy(Bson::Null)];
    let (receipt, requests) = reserved(&agent, &admission, damaged).await;
    assert_eq!(receipt.map_err(refusal), Err("corrupt"));
    assert!(requests.is_empty());
    let (receipt, requests) = reserved(&agent, &request(), vec![]).await;
    assert_eq!(receipt.map_err(refusal), Err("conflict"));
    assert!(requests.is_empty());
}

#[test]
fn an_earlier_command_is_a_conflict() {
    let command = Box::new(command_row_authority::command());
    let created = new_receipt(CommandReservationResult::Created(command.clone()));
    assert_eq!(created.map_err(refusal), Ok(command.receipt.clone()));
    let existing = new_receipt(CommandReservationResult::Existing(command));
    assert_eq!(existing.map_err(refusal), Err("conflict"));
}

#[test]
fn a_reservation_names_a_new_or_an_earlier_command() {
    let command = Box::new(command_row_authority::command());
    let new = reservation_answer(CommandReservationResult::Created(command.clone()));
    assert_eq!(new, Reserved::New(command.clone()));
    let earlier = reservation_answer(CommandReservationResult::Existing(command));
    assert_eq!(earlier, Reserved::Earlier);
}

/// The stored evidence of one first command. A test changes one part of it.
#[derive(Clone)]
struct Admitted {
    agent: Agent,
    agent_row: Document,
    command: Option<Document>,
    hold: Option<Document>,
    binding: Option<Document>,
}

fn key(receipt: &AdmissionReceipt) -> String {
    format!("command:{}", receipt.envelope.command_id)
}

/// A hold that no turn has used.
fn unused(agent: &Agent, key: &str) -> Document {
    doc! {"_id": key, "record": {
        "owner": agent.owner.as_str(), "agent_id": agent.id.as_str(),
        "turn_sequence": Bson::Null, "runtime_generation": Bson::Null,
        "reservation": {
            "policy": {
                "owner_day_limit": 1_000_i64, "turn_limit": 100_i64, "max_calls_per_turn": 10_i64,
                "day_timezone": "UTC", "input_token_units": 1_i64, "output_token_units": 1_i64,
                "max_unobserved_units": 10_i64, "usage_timeout_seconds": 60_i64,
            },
            "reserved_units": 100_i64, "observed": 0_i64, "last_usage_at": 0_i64,
            "final_usage_known": false, "stop": Bson::Null, "settled": false,
        },
    }}
}

impl Admitted {
    /// The evidence of this command of a startup that is still open.
    fn new(mut agent: Agent, admission: &AgentAdmission, command: &AdmittedAgentCommand) -> Self {
        let receipt = &command.receipt;
        if agent.conversation.first_message.is_none() {
            agent.conversation.first_message = Some(first_message(TEXT));
        }
        let keys = DeterministicKeyTree::new(agent.id.as_str(), OPERATION, 1);
        let mut row = records::document(command).unwrap();
        records::set_status(&mut row, records::PENDING_STARTUP).unwrap();
        row.insert(
            "startup_operation",
            doc! {
                "op_id": OPERATION,
                "admission_key": keys.supervisor_operation_key("open_agent_complete").as_str(),
            },
        );
        let input = input_evidence(admission).unwrap();
        Self {
            agent_row: doc! {
                "_id": agent.id.as_str(),
                "startup_command": record_bson(receipt).unwrap(),
                "startup_command_hold": key(receipt),
                "startup_first_input": input.clone(),
                ADMISSION_INPUT: input,
                "startup_command_origin": {"op_id": OPERATION, "originating_fence": 1_i64},
            },
            command: Some(row),
            hold: Some(unused(&agent, &key(receipt))),
            binding: None,
            agent,
        }
    }

    /// A command that the owner sent with the request.
    fn owner() -> Self {
        let agent = starting();
        let mut command = command_row_authority::command();
        let (id, response) = command_ids_at(OPERATION, 1, &agent);
        let receipt = &mut command.receipt;
        receipt.envelope.command_id = id;
        receipt.response_id = Some(response);
        receipt.envelope.source.kind = AgentSourceKind::Api;
        receipt.envelope.source.reference = OPERATION.into();
        Self::new(agent, &asked(AgentOrigin::Manual, None), &command)
    }

    /// A startup without a first command.
    fn silent() -> Self {
        let agent = starting();
        Self {
            agent_row: doc! {
                "_id": agent.id.as_str(), "startup_command": Bson::Null,
                "startup_command_hold": Bson::Null, "startup_first_input": Bson::Null,
                ADMISSION_INPUT: Bson::Null,
            },
            command: None,
            hold: None,
            binding: None,
            agent,
        }
    }

    fn with(&self, change: impl FnOnce(&mut Self)) -> Self {
        let mut changed = self.clone();
        change(&mut changed);
        changed
    }

    fn set(&self, field: &str, value: impl Into<Bson>) -> Self {
        self.with(|changed| {
            changed.agent_row.insert(field, value);
        })
    }

    fn receipt(&self) -> AdmissionReceipt {
        let receipt = self.agent_row.get_document("startup_command").unwrap();
        deserialize_from_document(receipt.clone()).unwrap()
    }

    /// Write another receipt on the Agent and on its command.
    fn resent(&self, change: impl FnOnce(&mut AdmissionReceipt)) -> Self {
        let mut receipt = self.receipt();
        change(&mut receipt);
        let receipt = record_bson(&receipt).unwrap();
        self.with(|changed| {
            let row = changed.command.as_mut().unwrap();
            let record = row.get_document_mut("record").unwrap();
            record.insert("receipt", receipt.clone());
            changed.agent_row.insert("startup_command", receipt);
        })
    }

    fn command(&mut self) -> &mut Document {
        self.command.as_mut().unwrap()
    }

    fn reservation(&mut self) -> &mut Document {
        let hold = self.hold.as_mut().unwrap();
        let record = hold.get_document_mut("record").unwrap();
        record.get_document_mut("reservation").unwrap()
    }

    /// What the evidence proves, or the text of its refusal, with the collections that were read.
    async fn proof(
        &self,
    ) -> (
        Result<(Option<AdmissionReceipt>, Option<String>, bool), String>,
        Vec<Document>,
    ) {
        let rows = [
            ("agent_commands", &self.command),
            ("model_budget", &self.hold),
            ("agent_reuse_bindings", &self.binding),
        ];
        let rows = rows
            .into_iter()
            .filter_map(|(name, row)| Some((name, row.clone()?)));
        let peer = peer(rows.collect()).await;
        let evidence = Evidence::new(&peer);
        let mut session = peer.client.start_session().await.unwrap();
        let proof = command_witness(evidence.rows(), &self.agent_row, &self.agent, &mut session);
        let proof = match proof.await {
            Ok(witness) => Ok((witness.receipt, witness.hold, witness.pending)),
            Err(GuardedWriteError::Invalid(text)) => Err(text),
            Err(GuardedWriteError::Mongo(error)) => panic!("{error}"),
        };
        (proof, peer.sent())
    }

    async fn refused(&self, text: &str) {
        assert_eq!(self.proof().await.0, Err(text.to_owned()));
    }

    /// The evidence proves its own receipt and hold.
    async fn proved(&self, pending: bool) {
        let receipt = self.receipt();
        let hold = self.hold.is_some().then(|| key(&receipt));
        let (proof, sent) = self.proof().await;
        assert_eq!(proof, Ok((Some(receipt), hold, pending)));
        assert_eq!(finds(&sent), ["agent_commands", "model_budget"]);
    }
}

const DISAGREES: &str = "startup command disagrees with its admission";
const FUNDING: &str = "invalid startup funding reservation";

#[tokio::test]
async fn a_startup_without_a_command_has_no_other_evidence() {
    let silent = Admitted::silent();
    let (proof, sent) = silent.proof().await;
    assert_eq!(proof, Ok((None, None, false)));
    assert_eq!(finds(&sent), ["agent_reuse_bindings"]);
    let filter = doc! {"agent_id": "agt_fixture", "startup_first_command": {"$exists": true}};
    assert_eq!(sent[0].get_document("filter").unwrap(), &filter);
    let reused = silent.with(|changed| changed.binding = Some(doc! {"_id": "binding"}));
    let missing = "reused Agent is missing its admitted startup command";
    reused.refused(missing).await;
    let unexpected = "unexpected startup command funding";
    let hold = silent.set("startup_command_hold", "command:other");
    hold.refused(unexpected).await;
    let input = silent.set("startup_first_input", doc! {});
    input.refused(unexpected).await;
    for (field, text) in [
        ("startup_command", "startup command evidence is absent"),
        ("startup_command_hold", "startup funding evidence is absent"),
        ("startup_first_input", "startup prompt evidence is absent"),
        (
            ADMISSION_INPUT,
            "original Agent admission prompt evidence is absent",
        ),
    ] {
        for case in [&silent, &Admitted::owner()] {
            let absent = case.with(|changed| {
                changed.agent_row.remove(field);
            });
            absent.refused(text).await;
        }
    }
}

#[tokio::test]
async fn a_changed_first_message_is_refused() {
    let own = Admitted::owner();
    own.proved(true).await;
    // An Agent admitted before the input was kept has only the input of its startup.
    own.set(ADMISSION_INPUT, Bson::Null).proved(true).await;
    // The conversation may already have settled its first message.
    let settled = own.with(|changed| changed.agent.conversation.first_message = None);
    settled.proved(true).await;
    let input = own.set(ADMISSION_INPUT, doc! {"purpose": "task"});
    let changed = "startup prompt differs from original Agent admission";
    input.refused(changed).await;
    let kept = "retained first prompt differs from Agent admission";
    for (field, value) in [
        ("purpose", Bson::from("setup")),
        ("payload_sha256", "f".repeat(64).into()),
        ("desktop", true.into()),
        ("desktop", "false".into()),
    ] {
        let other = own.with(|changed| {
            for input in ["startup_first_input", ADMISSION_INPUT] {
                let input = changed.agent_row.get_document_mut(input).unwrap();
                input.insert(field, value.clone());
            }
        });
        other.refused(kept).await;
    }
    let mut purpose = own.agent.clone();
    let first = purpose.conversation.first_message.as_mut().unwrap();
    first.purpose = Some(FirstMessagePurpose::Setup);
    own.with(|changed| changed.agent = purpose)
        .refused(kept)
        .await;
    let damaged = own.with(|changed| {
        for input in ["startup_first_input", ADMISSION_INPUT] {
            changed.agent_row.insert(input, "text");
        }
    });
    damaged.refused("startup prompt evidence is invalid").await;
}

#[test]
fn an_admitted_purpose_keeps_its_stored_form() {
    use StoredPurpose::{Missing, Named, Null, Other};
    assert_eq!(stored_purpose(None), Missing);
    for (value, form) in [
        (Bson::Null, Null),
        ("setup".into(), Named(PromptPurpose::Setup)),
        ("task".into(), Named(PromptPurpose::Task)),
        ("Task".into(), Other),
        ("".into(), Other),
        (1_i32.into(), Other),
        (doc! {"purpose": "task"}.into(), Other),
    ] {
        assert_eq!(stored_purpose(Some(&value)), form, "{value:?}");
    }
    // The names are the ones that the first message itself is stored with.
    for purpose in [FirstMessagePurpose::Setup, FirstMessagePurpose::Task] {
        let value = record_bson(&purpose).unwrap();
        assert!(matches!(stored_purpose(Some(&value)), Named(_)));
    }
}

#[tokio::test]
async fn a_purpose_counts_only_in_its_own_form() {
    let own = Admitted::owner();
    let legacy = own.with(|changed| {
        let first = changed.agent.conversation.first_message.as_mut();
        first.unwrap().purpose = None;
    });
    let admitted = |case: &Admitted, purpose: Option<Bson>| {
        case.with(|changed| {
            for input in ["startup_first_input", ADMISSION_INPUT] {
                let input = changed.agent_row.get_document_mut(input).unwrap();
                match &purpose {
                    Some(purpose) => input.insert("purpose", purpose.clone()),
                    None => input.remove("purpose"),
                };
            }
        })
    };
    admitted(&own, Some("task".into())).proved(true).await;
    admitted(&legacy, Some(Bson::Null)).proved(true).await;
    let kept = "retained first prompt differs from Agent admission";
    for (case, purpose) in [
        (&own, None),
        (&own, Some(Bson::Null)),
        (&own, Some("other".into())),
        (&own, Some(1_i32.into())),
        (&legacy, None),
        (&legacy, Some("task".into())),
        (&legacy, Some("other".into())),
    ] {
        admitted(case, purpose).refused(kept).await;
    }
}

#[tokio::test]
async fn a_command_that_disagrees_with_its_admission_is_refused() {
    let own = Admitted::owner();
    let absent = own.with(|changed| changed.command = None);
    absent.refused("startup command is absent").await;
    let request = own.with(|changed| {
        for input in ["startup_first_input", ADMISSION_INPUT] {
            let input = changed.agent_row.get_document_mut(input).unwrap();
            input.insert("command_sha256", "f".repeat(64));
        }
    });
    request
        .refused("startup command payload differs from admission")
        .await;
    for origin in [
        doc! {"op_id": OPERATION, "originating_fence": 0_i64},
        doc! {"op_id": OPERATION, "originating_fence": 2_i64},
        doc! {"op_id": "", "originating_fence": 1_i64},
        doc! {"op_id": "other", "originating_fence": 1_i64},
    ] {
        own.set("startup_command_origin", origin)
            .refused(DISAGREES)
            .await;
    }
    let operation = own.with(|changed| {
        let row = changed.command();
        row.insert("startup_operation", doc! {"op_id": OPERATION});
    });
    operation.refused(DISAGREES).await;
    // The Agent names another order of the same command.
    let receipt = own.with(|changed| {
        let receipt = changed.agent_row.get_document_mut("startup_command");
        receipt.unwrap().insert("agent_order", 8_i64);
    });
    receipt.refused(DISAGREES).await;
    for change in [
        (|receipt| receipt.response_id = None) as fn(&mut AdmissionReceipt),
        |receipt| receipt.envelope.source.reference = "other".into(),
        |receipt| receipt.envelope.source.kind = AgentSourceKind::UserInterface,
        |receipt| receipt.envelope.source.kind = AgentSourceKind::Trigger,
    ] {
        let (proof, sent) = own.resent(change).proof().await;
        assert!(proof.is_err());
        // The hold is not read for a refused command.
        assert_eq!(finds(&sent), ["agent_commands"]);
    }
}

/// The command that this request has stored, named by its binding.
pub(super) fn stored(
    binding: &mut TriggerFirstMessageBinding,
    request: CommandReservation,
) -> AdmittedAgentCommand {
    let mut command = command_row_authority::command();
    command.receipt = AdmissionReceipt {
        agent_order: 1,
        ..binding.receipt().clone()
    };
    (command.key_sha256, command.queue_deadline) = (request.key_sha256, request.queue_deadline);
    binding.bind_receipt(&command).unwrap();
    command
}

/// The onboarding's binding with its command.
pub(super) fn onboarding() -> (Agent, AgentAdmission, AdmittedAgentCommand) {
    let admission = asked(lifecycle(), Some(human("owner")));
    let mut agent = starting();
    agent.origin = lifecycle();
    agent.creation_fingerprint = admission.fingerprint().unwrap();
    agent
        .conversation
        .first_message
        .clone_from(&admission.first_message);
    let sandbox = retained_decisions::sandbox();
    let policy = ResourcePolicyFence {
        sandbox_id: sandbox.id.clone(),
        sandbox_created_at: sandbox.created_at.clone(),
        policy_revision: 0,
    };
    let owner = ResourceOwner::Person {
        subject: agent.owner.clone(),
    };
    let ids = command_ids_at(OPERATION, 1, &agent);
    let (mut binding, request) = TriggerFirstMessageBinding::prepare_onboarding(
        &admission, &agent, &sandbox, policy, owner, ids,
    )
    .unwrap();
    let command = stored(&mut binding, request);
    let first = agent.conversation.first_message.as_mut().unwrap();
    first.common_binding = Some(binding);
    (agent, admission, command)
}

#[tokio::test]
async fn every_sender_proves_its_first_command() {
    let (agent, admission, command) = onboarding();
    let exact = BoundMessage {
        agent: true,
        command: true,
        receipt: true,
    };
    let bound = |agent: &Agent, command: &AdmittedAgentCommand, receipt: &AdmissionReceipt| {
        match command_source(agent, command, receipt) {
            CommandSource::Bound(binding) => binding,
            other => panic!("{other:?}"),
        }
    };
    let receipt = &command.receipt;
    assert_eq!(bound(&agent, &command, receipt), Some(exact));
    Admitted::new(agent.clone(), &admission, &command)
        .proved(true)
        .await;

    let mut other = command.clone();
    other.key_sha256 = "f".repeat(64);
    let changed = BoundMessage {
        command: false,
        ..exact
    };
    assert_eq!(bound(&agent, &other, receipt), Some(changed));
    let mut later = receipt.clone();
    later.agent_order = 2;
    let changed = BoundMessage {
        receipt: false,
        ..exact
    };
    assert_eq!(bound(&agent, &command, &later), Some(changed));
    let mut moved = agent.clone();
    moved.workspace_id.0 = "wks_other".into();
    let changed = BoundMessage {
        agent: false,
        ..exact
    };
    assert_eq!(bound(&moved, &command, receipt), Some(changed));
    let mut unbound = agent.clone();
    let first = unbound.conversation.first_message.as_mut().unwrap();
    first.common_binding = None;
    assert_eq!(bound(&unbound, &command, receipt), None);
    let refused = Admitted::new(unbound.clone(), &admission, &command);
    refused.refused(DISAGREES).await;

    // Each kind of source has one name.
    for (kind, name) in [
        (AgentSourceKind::Api, "owner"),
        (AgentSourceKind::Trigger, "bound"),
        (AgentSourceKind::Onboarding, "bound"),
        (AgentSourceKind::UserInterface, "other"),
        (AgentSourceKind::Channel, "other"),
    ] {
        let mut receipt = receipt.clone();
        receipt.envelope.source.kind = kind;
        let source = match command_source(&agent, &command, &receipt) {
            CommandSource::Owner { .. } => "owner",
            CommandSource::Bound(_) => "bound",
            CommandSource::Other => "other",
        };
        assert_eq!(source, name);
    }

    // The owner needs no binding, and its message is the command.
    let own = Admitted::owner();
    let receipt = own.receipt();
    let message = |agent: &Agent, receipt: &AdmissionReceipt| {
        let command = command_row_authority::command();
        match command_source(agent, &command, receipt) {
            CommandSource::Owner {
                reference: OPERATION,
                subject: Some("owner"),
                owner: "owner",
                message,
            } => message.map(|message| (message.is_bound, message.is_command)),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(message(&own.agent, &receipt), Some((false, true)));
    assert_eq!(message(&agent, &receipt), Some((true, true)));
    let mut other = own.agent.clone();
    other.conversation.first_message = Some(first_message("Other text."));
    assert_eq!(message(&other, &receipt), Some((false, false)));
    other.conversation.first_message = None;
    assert_eq!(message(&other, &receipt), None);
    let mut launched = receipt;
    launched.envelope.actor = ResourceActor::Trigger {
        subject: SubjectId::new("owner"),
        launch_id: LaunchId("launch".into()),
    };
    let command = command_row_authority::command();
    let source = command_source(&own.agent, &command, &launched);
    assert!(matches!(source, CommandSource::Owner { subject: None, .. }));
}

#[tokio::test]
async fn a_waiting_hold_is_unused() {
    let own = Admitted::owner();
    // A turn that has the command may use its hold.
    let queued = own.with(|changed| records::set_status(changed.command(), "queued").unwrap());
    queued.proved(false).await;
    type Change = fn(&mut Admitted);
    let used: [Change; 7] = [
        |changed| {
            changed.reservation().insert("settled", true);
        },
        |changed| {
            changed.reservation().insert("stop", "invalid_policy");
        },
        |changed| {
            changed.reservation().insert("observed", 1_i64);
        },
        |changed| {
            changed.reservation().insert("final_usage_known", true);
        },
        |changed| {
            changed.reservation().insert("final_model_calls", 0_i64);
        },
        |changed| {
            let hold = changed.hold.as_mut().unwrap();
            let record = hold.get_document_mut("record").unwrap();
            record.insert("turn_sequence", 3_i64);
        },
        |changed| {
            let hold = changed.hold.as_mut().unwrap();
            let record = hold.get_document_mut("record").unwrap();
            record.insert("runtime_generation", 1_i64);
        },
    ];
    for change in used {
        own.with(change).refused(FUNDING).await;
        queued.with(change).proved(false).await;
    }
    let damaged: [Change; 5] = [
        |changed| {
            changed.reservation().insert("reserved_units", 0_i64);
        },
        |changed| {
            let policy = changed.reservation().get_document_mut("policy").unwrap();
            policy.insert("day_timezone", "Nowhere/Nothing");
        },
        |changed| {
            let hold = changed.hold.as_mut().unwrap();
            let record = hold.get_document_mut("record").unwrap();
            record.insert("owner", "other");
        },
        |changed| {
            let hold = changed.hold.as_mut().unwrap();
            let record = hold.get_document_mut("record").unwrap();
            record.insert("agent_id", "agt_other");
        },
        |changed| {
            let hold = changed.hold.as_mut().unwrap();
            hold.get_document_mut("record").unwrap().remove("owner");
        },
    ];
    for change in damaged {
        own.with(change).refused(FUNDING).await;
        queued.with(change).refused(FUNDING).await;
    }
    assert!(command_waits(Some("pending_startup")));
    assert!(!command_waits(Some("queued")) && !command_waits(None));
}

#[tokio::test]
async fn the_agent_names_the_hold_of_its_command() {
    assert_eq!(stored_hold(&Bson::Null), StoredHold::Null);
    assert_eq!(stored_hold(&"key".into()), StoredHold::Key("key"));
    assert_eq!(stored_hold(&Bson::Int32(1)), StoredHold::Other);
    for (kind, value) in super::bson_values::every_value() {
        let form = match kind {
            "Null" => StoredHold::Null,
            "String" => StoredHold::Key("1"),
            _ => StoredHold::Other,
        };
        assert_eq!(stored_hold(&value), form, "{kind}");
    }
    let own = Admitted::owner();
    let free = own
        .set("startup_command_hold", Bson::Null)
        .with(|changed| changed.hold = None);
    free.proved(true).await;
    let disagrees = "startup funding disagrees with its admission";
    let lost = own.with(|changed| changed.hold = None);
    lost.refused(disagrees).await;
    for hold in [Bson::Null, "command:other".into(), Bson::Int32(1)] {
        own.set("startup_command_hold", hold)
            .refused(disagrees)
            .await;
    }
}

async fn recorded(
    fence: u64,
    command: Option<&AdmissionReceipt>,
    hold: Option<Document>,
    matched: i32,
) -> (Result<Option<String>, &'static str>, Vec<Document>) {
    let agent = starting();
    let mut stored = vec![("agents", agent_row(&agent, lease("start_agent", 3)))];
    stored.extend(hold.map(|hold| ("model_budget", hold)));
    let rows = Rows(stored);
    let peer = Peer::start(move |command| match command.get_str("update") {
        Ok(_) => Some(doc! {"ok": 1, "n": matched, "nModified": matched}),
        Err(_) => rows.answer(command),
    })
    .await;
    let evidence = Evidence::new(&peer);
    let mut session = peer.client.start_session().await.unwrap();
    let input = Bson::from("first input");
    let written = record(evidence.rows(), &agent, command, input, fence, &mut session);
    let written = written.await.map_err(refusal);
    let updates = peer.sent().into_iter();
    (
        written,
        updates
            .filter(|command| command.contains_key("update"))
            .collect(),
    )
}

#[tokio::test]
async fn the_evidence_is_written_under_the_admitted_fence() {
    let own = Admitted::owner();
    let receipt = own.receipt();
    let set = |updates: &[Document]| {
        let [update] = updates else {
            panic!("one update")
        };
        let update = update.get_array("updates").unwrap()[0].as_document();
        let update = update.unwrap().clone();
        let filter = update.get_document("q").unwrap();
        assert_eq!(filter.get_str("_id").unwrap(), "agt_fixture");
        assert!(filter.to_string().contains("starting"));
        let change = update.get_document("u").unwrap();
        change.get_document("$set").unwrap().clone()
    };
    let origin = doc! {"op_id": OPERATION, "originating_fence": 3_i64};
    let (written, updates) = recorded(3, Some(&receipt), own.hold.clone(), 1).await;
    assert_eq!(written, Ok(Some(key(&receipt))));
    let expected = doc! {
        "startup_command": record_bson(&receipt).unwrap(),
        "startup_command_hold": key(&receipt),
        "startup_first_input": "first input",
        "startup_command_origin": origin.clone(),
    };
    assert_eq!(set(&updates), expected);
    let (written, updates) = recorded(3, None, None, 1).await;
    assert_eq!(written, Ok(None));
    let expected = doc! {
        "startup_command": Bson::Null, "startup_command_hold": Bson::Null,
        "startup_first_input": "first input", "startup_command_origin": origin,
    };
    assert_eq!(set(&updates), expected);
    // Another operation, or a hold that is already used, writes nothing.
    for fence in [2, 4] {
        let (written, updates) = recorded(fence, Some(&receipt), None, 1).await;
        assert_eq!((written, updates.len()), (Err("conflict"), 0));
    }
    let mut spent = own.clone();
    spent.reservation().insert("observed", 1_i64);
    let (written, updates) = recorded(3, Some(&receipt), spent.hold, 1).await;
    assert_eq!((written, updates.len()), (Err("corrupt"), 0));
    // The row moved on between the read and the update.
    let (written, updates) = recorded(3, None, None, 0).await;
    assert!(written.is_err());
    assert_eq!(updates.len(), 1);
}

#[tokio::test]
async fn a_release_counts_only_for_its_own_startup() {
    let own = Admitted::owner();
    let receipt = own.receipt();
    let started: ActiveOpLease = deserialize_from_document(lease("start_agent", 3)).unwrap();
    let operation = doc! {"op_id": OPERATION, "admission_key": "key"};
    let mut row = own.command.clone().unwrap();
    records::set_status(&mut row, "queued").unwrap();
    row.insert("startup_operation", operation.clone());
    row.insert("startup_release_fence", 3_i64);
    let released = async |row: Option<Document>| {
        let rows = row.map(|row| ("agent_commands", row));
        let peer = peer(rows.into_iter().collect()).await;
        let evidence = Evidence::new(&peer);
        let mut session = peer.client.start_session().await.unwrap();
        let released = release_matches(
            &evidence.commands,
            &own.agent,
            &started,
            &receipt,
            &operation,
            &mut session,
        );
        let released = released.await.ok().unwrap();
        let sent = peer.sent();
        let filter = doc! {
            "_id": receipt.envelope.command_id.as_str(), "agent_id": "agt_fixture",
        };
        assert_eq!(sent[0].get_document("filter").unwrap(), &filter);
        released
    };
    assert!(released(Some(row.clone())).await);
    assert!(!released(None).await);
    for (field, value) in [
        ("startup_operation", Bson::from(doc! {"op_id": OPERATION})),
        ("startup_release_fence", 2_i64.into()),
        ("startup_release_fence", 3_i32.into()),
        ("status", "running".into()),
    ] {
        // The last one no longer agrees with its own record.
        let mut other = row.clone();
        other.insert(field, value);
        assert!(!released(Some(other)).await, "{field}");
    }
    let mut waiting = row.clone();
    records::set_status(&mut waiting, records::PENDING_STARTUP).unwrap();
    assert!(!released(Some(waiting)).await);
    let record = row.get_document_mut("record").unwrap();
    let receipt = record.get_document_mut("receipt").unwrap();
    receipt.insert("agent_order", 8_i64);
    assert!(!released(Some(row)).await);
    for status in [
        "queued",
        "running",
        "in_progress",
        "waiting_action",
        "completed",
        "failed",
        "cancelled",
        "interrupted",
    ] {
        let release = Release {
            names_operation: true,
            fence: Some(3),
            status: Some(status),
            same_receipt: true,
        };
        assert!(command_is_released(release, 3), "{status}");
    }
}

#[tokio::test]
async fn a_command_error_keeps_its_category() {
    let refused = command_guard_error(CommandApplyError::Domain(CommandLedgerError::Conflict));
    let GuardedWriteError::Invalid(text) = refused else {
        panic!("a refusal is invalid evidence");
    };
    assert_eq!(text, CommandLedgerError::Conflict.to_string());
    let peer = Peer::start(|_| {
        Some(doc! {"ok": 0, "code": 8_000, "codeName": "Fixture", "errmsg": "command fixture"})
    })
    .await;
    let database = peer.client.database("peer_fixture");
    let error = database.run_command(doc! {"ping": 1}).await.unwrap_err();
    let kept = command_guard_error(CommandApplyError::Driver(error));
    assert!(
        matches!(kept, GuardedWriteError::Mongo(error) if error.to_string().contains("command fixture"))
    );
}
