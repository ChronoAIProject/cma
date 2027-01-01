//! The first command of an admitted Agent: its reservation, its evidence and its release.
use cma_kit_mongo::record_bson;
use futures_util::future::BoxFuture;
use layer2_core::{
    admission::AdmissionCause,
    budget::TurnReservation,
    resource_access::{
        ResourceAccessStoreError, ResourceActor, ResourceOwner, ResourcePolicyFence,
        ResourcePolicyRecord,
    },
    sandbox::{
        agent_io::{
            command_key_digest, AdmissionReceipt, AdmittedAgentCommand, AgentAuthorizationRevision,
            AgentCommand, AgentCommandEnvelope, AgentCommandPolicy as _, AgentCommandSource,
            AgentSourceKind, CommandReservation, CommandReservationResult, AGENT_IO_SCHEMA_VERSION,
            MAX_COMMAND_QUEUE_CAPACITY,
        },
        lifecycle::ActiveOpLease,
        store::{AgentAdmission, SandboxMutationGuard, SandboxStoreError},
        Agent, AgentOrigin, FirstMessageRecord, Sandbox,
    },
    DeterministicKeyTree,
};
use mongodb::{
    bson::{deserialize_from_bson, deserialize_from_document, doc, Bson, Document},
    ClientSession, Collection,
};

use super::{command_ids_at, first_input, rules::PromptPurpose, startup_evidence, ADMISSION_INPUT};
use crate::{
    agent_admission_errors::{helper_error::HelperError, ApplyError},
    agent_commands::{records::read as read_command, ApplyError as CommandApplyError},
    agent_log_segments::startup_failure::claim::StartupCommandWitness,
    create_rollback::startup_operation_id,
    guarded::{GuardedWriteError, TransitionOutcome},
    guarded_update,
};

#[doc(hidden)]
pub mod rules;
pub use rules::AdmissionPath;
use rules::{
    admission_path, agent_is_starting, command_is_admitted, command_is_released, command_waits,
    first_evidence, first_reservation, funding_is_valid, hold_is_recorded, is_exactly,
    message_is_admitted, newly_reserved, operation_starts_agent, path_attaches, sender_evidence,
    stands_without_command, startup_is_held, BoundMessage, CommandSource, FirstEvidence,
    FirstRequest, FundUse, FundedCommand, KeptMessage, OwnMessage, Release, RequestOrigin,
    Reserved, SenderEvidence, StoredCommand, StoredEvidence, StoredHold, StoredPurpose,
};

const FIELD: &str = "startup_command";
const STARTUP_INPUT: &str = "startup_first_input";
const HOLD_FIELD: &str = "startup_command_hold";
const COMMAND_ORIGIN: &str = "startup_command_origin";

/// The rows that keep the evidence of a first command, each in the handle of the application.
#[derive(Clone, Copy)]
pub struct EvidenceRows<'a> {
    pub agents: &'a Collection<Document>,
    pub commands: &'a Collection<Document>,
    pub reuse_bindings: &'a Collection<Document>,
    pub model_budget: &'a Collection<Document>,
}

/// Reserve a command in the transaction of the admission.
pub type ReserveCommand<S> =
    for<'a> fn(
        &'a S,
        &'a CommandReservation,
        AdmissionCause,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<CommandReservationResult, ApplyError>>;

/// What the reservation of a first command borrows from the application.
pub struct ReservationWork<'c, S> {
    pub store: &'c S,
    pub agents: &'c Collection<Document>,
    pub policies: &'c Collection<Document>,
    pub read_policy: fn(&Document) -> Result<ResourcePolicyRecord, ResourceAccessStoreError>,
    pub reserve_startup: ReserveCommand<S>,
    pub reserve: ReserveCommand<S>,
}

impl AdmissionPath {
    // formal: core — Name the path of the first message of a request, or refuse a lifecycle request without its owner. | Layer 2 admission request | Hand over the message, the origin and the ordinary subject of the creator, and trace the answer. | agent_admission::first_command::rules::admission_path
    pub fn classify(admission: &AgentAdmission) -> Result<Self, SandboxStoreError> {
        let creator = admission.created_by.as_ref();
        let request = FirstRequest {
            has_message: admission.first_message.is_some(),
            origin: request_origin(&admission.origin),
            subject: creator
                .and_then(ResourceActor::ordinary_subject)
                .map(|subject| subject.as_str()),
            owner: admission.owner.as_str(),
        };
        let path = admission_path(request).map_err(|_| {
            tracing::debug!("Refused lifecycle first message without trusted owner attribution");
            SandboxStoreError::FirstMessageAttributionInvalid
        })?;
        tracing::debug!(?path, "Selected first-message admission path");
        Ok(path)
    }

    // formal: core — Tell whether this path binds the first message to the Agent. | Path type of this module | Hand over the path unchanged. | agent_admission::first_command::rules::path_attaches
    pub fn attaches(self) -> bool {
        path_attaches(self)
    }
}

#[doc(hidden)]
// formal: blocked — Name what requested an Agent. | Layer 2 Agent origin | A Trigger and a lifecycle operation keep their names, and a manual request and a Workspace profile are other requests. | agent_first_command::every_origin_has_its_name
pub fn request_origin(origin: &AgentOrigin) -> RequestOrigin {
    match origin {
        AgentOrigin::Trigger { .. } => RequestOrigin::Trigger,
        AgentOrigin::Lifecycle { .. } => RequestOrigin::Lifecycle,
        AgentOrigin::Manual | AgentOrigin::WorkspaceProfile { .. } => RequestOrigin::Other,
    }
}

// formal: core — Reserve the first message of a request as the command of its owner. | MongoDB driver, Layer 2 command types and the application's reservation | Read the stored policy and the startup before the command is named, and accept only a new command. Also decided by agent_admission::first_command::rules::is_exactly. | agent_admission::first_command::rules::first_reservation
pub async fn reserve<S>(
    work: ReservationWork<'_, S>,
    admission: &AgentAdmission,
    agent: &Agent,
    sandbox: &Sandbox,
    session: &mut ClientSession,
) -> Result<AdmissionReceipt, ApplyError> {
    let first = admission.first_message.as_ref().ok_or_else(conflict)?;
    let actor = admission
        .created_by
        .clone()
        .unwrap_or_else(|| ResourceActor::Human {
            subject: agent.owner.clone(),
        });
    let subject = actor.ordinary_subject().map(|subject| subject.as_str());
    if !is_exactly(subject, agent.owner.as_str()) {
        return Err(SandboxStoreError::FirstMessageAttributionInvalid.into());
    }
    let policy = work
        .policies
        .find_one(doc! {"_id": sandbox.id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .as_ref()
        .map(work.read_policy)
        .transpose()
        .map_err(corrupt)?;
    let startup = startup_lease(work.agents, agent, session).await?;
    let reservation = first_reservation(
        startup.as_ref().map(ActiveOpLease::originating_fence),
        policy.as_ref().map(|policy| policy.revision),
    );
    let op_id = startup.map_or_else(
        || startup_operation_id(&admission.origin, &admission.owner, &admission.creation_key),
        |lease| lease.op_id,
    );
    let (command_id, response_id) = command_ids_at(&op_id, reservation.fence, agent);
    let command = AgentCommand::message(first.text.clone());
    let request = CommandReservation {
        binding: None,
        envelope: AgentCommandEnvelope {
            continuation: None,
            schema_version: AGENT_IO_SCHEMA_VERSION,
            command_id,
            agent_id: agent.id.clone(),
            owner: policy.map_or_else(
                || ResourceOwner::Person {
                    subject: agent.owner.clone(),
                },
                |policy| policy.owner,
            ),
            actor,
            source: AgentCommandSource {
                kind: AgentSourceKind::Api,
                reference: op_id.clone(),
            },
            correlation_id: op_id.clone(),
            request_fingerprint: command.fingerprint().map_err(corrupt)?,
            authorization: AgentAuthorizationRevision {
                authority_id: format!("agent-startup:{op_id}"),
                policy_revision: reservation.authorized,
                grant_revision: None,
                replay_principal: None,
            },
            command,
        },
        key_sha256: command_key_digest(&op_id).map_err(corrupt)?,
        response_id: Some(response_id),
        admitted_at: admission.event_at.clone(),
        queue_deadline: "9999-12-31T23:59:59Z".to_owned(),
        queue_capacity: MAX_COMMAND_QUEUE_CAPACITY,
        expected_agent_revision: agent.revision,
        parent: SandboxMutationGuard::capture(sandbox),
        policy: ResourcePolicyFence {
            sandbox_id: sandbox.id.clone(),
            sandbox_created_at: sandbox.created_at.clone(),
            policy_revision: reservation.policy,
        },
        authority_deadline: None,
        admission_audit: None,
    };
    let reserve = if reservation.waits {
        work.reserve_startup
    } else {
        work.reserve
    };
    let cause = admission.admission_cause();
    new_receipt(reserve(work.store, &request, cause, session).await?)
}

#[doc(hidden)]
// formal: core — Hand out the receipt of a new command only. | Layer 2 reservation result | An earlier command of the same key is a conflict, because this Agent is new to it. | agent_admission::first_command::rules::newly_reserved
pub fn new_receipt(result: CommandReservationResult) -> Result<AdmissionReceipt, ApplyError> {
    let command = newly_reserved(reservation_answer(result)).map_err(|_| conflict())?;
    Ok(command.receipt)
}

#[doc(hidden)]
// formal: blocked — Name what a reservation has found. | Layer 2 reservation result | The stored type has no specification here. Each of its two answers has one name, and the new command is handed on unchanged. | agent_first_command::a_reservation_names_a_new_or_an_earlier_command
pub fn reservation_answer(result: CommandReservationResult) -> Reserved<Box<AdmittedAgentCommand>> {
    match result {
        CommandReservationResult::Created(command) => Reserved::New(command),
        CommandReservationResult::Existing(_) => Reserved::Earlier,
    }
}

// formal: core — Read the operation that starts this Agent. | MongoDB driver and BSON | Read nothing for an Agent that is not starting, and refuse a missing row or the lease of another operation. Also decided by agent_admission::first_command::rules::operation_starts_agent. | agent_admission::first_command::rules::agent_is_starting
pub async fn startup_lease(
    agents: &Collection<Document>,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Option<ActiveOpLease>, ApplyError> {
    if !agent_is_starting(agent.status) {
        return Ok(None);
    }
    let row = agents
        .find_one(doc! {"_id": agent.id.as_str(), "status": "starting"})
        .projection(doc! {"op_lease": 1})
        .session(session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(conflict)?;
    let lease = row.get_document("op_lease").map_err(corrupt)?.clone();
    let lease: ActiveOpLease = deserialize_from_document(lease).map_err(corrupt)?;
    if !operation_starts_agent(lease.op_kind) {
        return Err(conflict());
    }
    Ok(Some(lease))
}

// formal: core — Write the evidence of the first command on the row of its Starting Agent. | MongoDB driver and BSON | Name the operation, the receipt, the input and the hold in one guarded update, and refuse an update that applied to no row. | agent_admission::first_command::rules::startup_is_held
pub async fn record(
    rows: EvidenceRows<'_>,
    agent: &Agent,
    command: Option<&AdmissionReceipt>,
    admission_input: Bson,
    fence: u64,
    session: &mut ClientSession,
) -> Result<Option<String>, ApplyError> {
    let lease = startup_lease(rows.agents, agent, session)
        .await?
        .ok_or_else(conflict)?;
    if !startup_is_held(lease.op_fence, fence) {
        return Err(conflict());
    }
    let origin = doc! {
        "op_id": &lease.op_id,
        "originating_fence": i64::try_from(lease.originating_fence()).map_err(corrupt)?,
    };
    let encoded = record_bson(&command).map_err(corrupt)?;
    let hold = match command {
        Some(command) => command_hold(rows, agent, command, true, session)
            .await
            .map_err(HelperError::from)?,
        None => None,
    };
    let outcome = guarded_update!(
        rows.agents,
        session,
        agent.id.as_str(),
        fence,
        "starting",
        doc! {"$set": {FIELD: encoded, HOLD_FIELD: record_bson(&hold).map_err(corrupt)?,
        STARTUP_INPUT: admission_input, COMMAND_ORIGIN: origin}},
    )
    .await
    .map_err(HelperError::from)?;
    if outcome != TransitionOutcome::Applied {
        return Err(conflict());
    }
    Ok(hold)
}

// formal: core — Prove the first command that the row of an Agent names. | BSON Agent row | Refuse a row without one of its four fields, and without a command also a reuse that admitted one. | agent_admission::first_command::rules::first_evidence
pub async fn command_witness(
    rows: EvidenceRows<'_>,
    agent_row: &Document,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<StartupCommandWitness, GuardedWriteError> {
    let field = |name: &str, missing: &str| agent_row.get(name).ok_or_else(|| invalid(missing));
    let command = field(FIELD, "startup command evidence is absent")?;
    let hold = field(HOLD_FIELD, "startup funding evidence is absent")?;
    let input = field(STARTUP_INPUT, "startup prompt evidence is absent")?;
    let admitted = field(
        ADMISSION_INPUT,
        "original Agent admission prompt evidence is absent",
    )?;
    let stored = StoredEvidence {
        same_input: (*admitted != Bson::Null).then(|| admitted == input),
        has_command: *command != Bson::Null,
        has_hold: *hold != Bson::Null,
        has_input: *input != Bson::Null,
    };
    match first_evidence(stored) {
        FirstEvidence::ChangedInput => Err(invalid(
            "startup prompt differs from original Agent admission",
        )),
        FirstEvidence::UnexpectedFunding => Err(invalid("unexpected startup command funding")),
        FirstEvidence::NoCommand => {
            require_no_reused_command(rows, agent, session).await?;
            Ok(StartupCommandWitness {
                receipt: None,
                hold: None,
                pending: false,
            })
        }
        FirstEvidence::Command => {
            let input = input
                .as_document()
                .ok_or_else(|| invalid("startup prompt evidence is invalid"))?;
            let expected = deserialize_from_bson(command.clone()).map_err(invalid)?;
            let (actual, pending) =
                admitted_hold(rows, (agent_row, input), agent, &expected, session).await?;
            if !hold_is_recorded(stored_hold(hold), actual.as_deref()) {
                return Err(invalid("startup funding disagrees with its admission"));
            }
            Ok(StartupCommandWitness {
                receipt: Some(expected),
                hold: actual,
                pending,
            })
        }
    }
}

// formal: core — Refuse an Agent without a first command when its reuse admitted one. | MongoDB driver | One find names this Agent and the field of its first command, in the snapshot of the session. | agent_admission::first_command::rules::stands_without_command
async fn require_no_reused_command(
    rows: EvidenceRows<'_>,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<(), GuardedWriteError> {
    let filter = doc! {
        "agent_id": agent.id.as_str(), "startup_first_command": {"$exists": true},
    };
    let bound = startup_evidence(rows.reuse_bindings, filter, session)
        .projection(doc! {"_id": 1})
        .session(session)
        .await?;
    if stands_without_command(bound.is_some()) {
        Ok(())
    } else {
        Err(invalid(
            "reused Agent is missing its admitted startup command",
        ))
    }
}

// formal: core — Read the hold of the recorded command after the command itself is proved, and whether it still waits. | MongoDB driver and BSON | Compare the command with the admitted input and the kept first message before its startup and its hold are read. Also decided by agent_admission::first_command::rules::is_exactly, agent_admission::first_command::rules::message_is_admitted. | agent_admission::first_command::rules::command_waits
async fn admitted_hold(
    rows: EvidenceRows<'_>,
    (agent_row, input): (&Document, &Document),
    agent: &Agent,
    expected: &AdmissionReceipt,
    session: &mut ClientSession,
) -> Result<(Option<String>, bool), GuardedWriteError> {
    let envelope = &expected.envelope;
    let filter = doc! {"_id": envelope.command_id.as_str(), "agent_id": agent.id.as_str()};
    let row = startup_evidence(rows.commands, filter, session)
        .session(&mut *session)
        .await?
        .ok_or_else(|| invalid("startup command is absent"))?;
    let requested = input.get_str("command_sha256").ok();
    if !is_exactly(requested, &envelope.request_fingerprint) {
        return Err(invalid("startup command payload differs from admission"));
    }
    let command = read_command(&row).map_err(invalid)?;
    if let Some(first) = &agent.conversation.first_message {
        if !message_is_admitted(kept_message(input, first)) {
            return Err(invalid(
                "retained first prompt differs from Agent admission",
            ));
        }
    }
    if !command_agrees(agent, agent_row, &row, &command, expected)? {
        return Err(invalid("startup command disagrees with its admission"));
    }
    let pending = command_waits(row.get_str("status").ok());
    let hold = command_hold(rows, agent, expected, pending, session).await?;
    Ok((hold, pending))
}

// formal: blocked — Set the admitted input beside the first message that the Agent kept. | BSON and the Layer 2 first message | Each value is read from its own field, and a payload or a desktop choice of another type counts as missing. | agent_first_command::a_changed_first_message_is_refused
fn kept_message<'a>(input: &'a Document, first: &'a FirstMessageRecord) -> KeptMessage<'a> {
    let kept = first_input(first);
    KeptMessage {
        admitted_purpose: stored_purpose(input.get("purpose")),
        purpose: kept.purpose,
        admitted_payload: input.get_str("payload_sha256").ok(),
        payload: kept.payload,
        admitted_desktop: input.get_bool("desktop").ok(),
        desktop: first.desktop,
    }
}

#[doc(hidden)]
// formal: blocked — Name the purpose that the admitted input stores. | BSON value | The two purposes, null and an absent field keep their meaning, and every other value is an unknown purpose. | agent_first_command::an_admitted_purpose_keeps_its_stored_form
pub fn stored_purpose(value: Option<&Bson>) -> StoredPurpose {
    match value {
        None => StoredPurpose::Missing,
        Some(Bson::Null) => StoredPurpose::Null,
        Some(Bson::String(name)) if name == "setup" => StoredPurpose::Named(PromptPurpose::Setup),
        Some(Bson::String(name)) if name == "task" => StoredPurpose::Named(PromptPurpose::Task),
        Some(_) => StoredPurpose::Other,
    }
}

// formal: core — Compare a stored command with the startup and the receipt that its Agent names. | BSON and the Layer 2 key tree | Derive both identities and the operation key from the recorded origin. | agent_admission::first_command::rules::command_is_admitted
fn command_agrees(
    agent: &Agent,
    agent_row: &Document,
    row: &Document,
    command: &AdmittedAgentCommand,
    expected: &AdmissionReceipt,
) -> Result<bool, GuardedWriteError> {
    let origin = agent_row.get_document(COMMAND_ORIGIN).map_err(invalid)?;
    let operation = origin.get_str("op_id").map_err(invalid)?;
    let fence = origin.get_i64("originating_fence").map_err(invalid)?;
    let fence = u64::try_from(fence).map_err(invalid)?;
    let keys = DeterministicKeyTree::new(agent.id.as_str(), operation, fence);
    let key = keys.supervisor_operation_key("open_agent_complete");
    let identity = doc! {"op_id": operation, "admission_key": key.as_str()};
    let (command_id, response_id) = command_ids_at(operation, fence, agent);
    Ok(command_is_admitted(StoredCommand {
        operation,
        fence,
        names_operation: row.get_document("startup_operation").ok() == Some(&identity),
        command: (expected.envelope.command_id.as_str(), command_id.as_str()),
        response: (
            expected.response_id.as_ref().map(|id| id.as_str()),
            response_id.as_str(),
        ),
        agent: (expected.envelope.agent_id.as_str(), agent.id.as_str()),
        same_receipt: command.receipt == *expected,
        source: command_source(agent, command, expected),
    }))
}

#[doc(hidden)]
// formal: core — Name the sender of a first command with the evidence that it needs. | Layer 2 command source and first message binding | Each comparison of the whole command, the whole receipt and the Agent is made by its own type. | agent_admission::first_command::rules::sender_evidence
pub fn command_source<'a>(
    agent: &'a Agent,
    command: &AdmittedAgentCommand,
    expected: &'a AdmissionReceipt,
) -> CommandSource<'a> {
    let first = agent.conversation.first_message.as_ref();
    let envelope = &expected.envelope;
    match sender_evidence(envelope.source.kind) {
        SenderEvidence::Owner => CommandSource::Owner {
            reference: &envelope.source.reference,
            subject: envelope
                .actor
                .ordinary_subject()
                .map(|subject| subject.as_str()),
            owner: agent.owner.as_str(),
            message: first.map(|first| OwnMessage {
                is_bound: first.common_binding.is_some(),
                is_command: envelope.command == AgentCommand::message(first.text.clone()),
            }),
        },
        SenderEvidence::Binding => {
            let binding = first.and_then(|first| first.common_binding.as_ref());
            CommandSource::Bound(binding.map(|binding| BoundMessage {
                agent: binding.require_agent(agent).is_ok(),
                command: binding.require_command(command).is_ok(),
                receipt: binding.receipt() == expected,
            }))
        }
        SenderEvidence::Nothing => CommandSource::Other,
    }
}

#[doc(hidden)]
// formal: blocked — Name the hold that the row of an Agent keeps. | BSON value | Null and a text keep their meaning, and every other type is damaged evidence. | agent_first_command::the_agent_names_the_hold_of_its_command
pub fn stored_hold(value: &Bson) -> StoredHold<'_> {
    match value {
        Bson::Null => StoredHold::Null,
        Bson::String(key) => StoredHold::Key(key),
        _ => StoredHold::Other,
    }
}

// formal: core — Read the hold of a first command under its own key. | MongoDB driver and BSON | Find nothing for a command without a hold, and compare every field of a stored one. | agent_admission::first_command::rules::funding_is_valid
async fn command_hold(
    rows: EvidenceRows<'_>,
    agent: &Agent,
    command: &AdmissionReceipt,
    waits: bool,
    session: &mut ClientSession,
) -> Result<Option<String>, GuardedWriteError> {
    let key = format!("command:{}", command.envelope.command_id);
    let row = startup_evidence(rows.model_budget, doc! {"_id": &key}, session)
        .session(session)
        .await?;
    let Some(row) = row else { return Ok(None) };
    let hold = row.get_document("record").map_err(invalid)?;
    let reservation = hold.get_document("reservation").map_err(invalid)?.clone();
    let reservation: TurnReservation = deserialize_from_document(reservation).map_err(invalid)?;
    let has = |name: &str| hold.get(name).is_some_and(|value| *value != Bson::Null);
    let funded = FundedCommand {
        key: (row.get_str("_id").ok(), key.as_str()),
        owner: (hold.get_str("owner").ok(), agent.owner.as_str()),
        agent: (hold.get_str("agent_id").ok(), agent.id.as_str()),
        policy_is_valid: reservation.policy.validate().is_ok(),
        reserved_units: reservation.reserved_units,
        used: FundUse {
            settled: reservation.settled,
            stopped: reservation.stop.is_some(),
            observed: reservation.observed,
            usage_is_final: reservation.final_usage_known,
            has_model_calls: reservation.final_model_calls.is_some(),
            has_turn: has("turn_sequence"),
            has_runtime: has("runtime_generation"),
        },
    };
    if !funding_is_valid(funded, waits) {
        return Err(invalid("invalid startup funding reservation"));
    }
    Ok(Some(key))
}

// formal: core — Compare a released first command with the startup that released it. | MongoDB driver and BSON | Read the command of this Agent, and find no release without its row. | agent_admission::first_command::rules::command_is_released
pub async fn release_matches(
    commands: &Collection<Document>,
    agent: &Agent,
    lease: &ActiveOpLease,
    expected: &AdmissionReceipt,
    expected_operation: &Document,
    session: &mut ClientSession,
) -> Result<bool, GuardedWriteError> {
    let fence = i64::try_from(lease.op_fence).map_err(invalid)?;
    let command = expected.envelope.command_id.as_str();
    let Some(row) = commands
        .find_one(doc! {"_id": command, "agent_id": agent.id.as_str()})
        .session(session)
        .await?
    else {
        return Ok(false);
    };
    let release = Release {
        names_operation: row.get_document("startup_operation").ok() == Some(expected_operation),
        fence: row.get_i64("startup_release_fence").ok(),
        status: row.get_str("status").ok(),
        same_receipt: read_command(&row).is_ok_and(|record| record.receipt == *expected),
    };
    Ok(command_is_released(release, fence))
}

// formal: blocked — Report a refused command as invalid evidence and keep the driver error. | Command error with a MongoDB driver payload | Each of the two categories keeps its payload, and a refusal keeps its text. | agent_first_command::a_command_error_keeps_its_category
pub fn command_guard_error(error: CommandApplyError) -> GuardedWriteError {
    match error {
        CommandApplyError::Domain(error) => invalid(error),
        CommandApplyError::Driver(error) => error.into(),
    }
}

// formal: no decision — Report damaged evidence with its own text.
fn invalid(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}

// formal: no decision — Report damaged admission data with its own text.
fn corrupt(error: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
}

// formal: no decision — Name the conflict of an admission.
fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}
