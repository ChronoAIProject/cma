use crate::store::agent_admission::{startup_evidence, ApplyError};
use crate::store::agent_commands;
use crate::store::agents::startup_operation_id;
use crate::store::sandbox_mongo::{record_bson, MongoSandboxStore};
use cma_am_mongo_primitives::guarded::{GuardedWriteError, TransitionOutcome};
use cma_am_mongo_primitives::guarded_update;
use layer2_core::resource_access::{ResourceActor, ResourceOwner, ResourcePolicyFence};
use layer2_core::sandbox::agent_io::{
    command_key_digest, AdmissionReceipt, AgentAuthorizationRevision, AgentCommand,
    AgentCommandEnvelope, AgentCommandSource, AgentSourceKind, CommandReservation,
    CommandReservationResult, AGENT_IO_SCHEMA_VERSION, MAX_COMMAND_QUEUE_CAPACITY,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{
    store::{AgentAdmission, SandboxMutationGuard, SandboxStoreError},
    Agent, AgentOrigin, Sandbox,
};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

const FIELD: &str = "startup_command";
pub(in crate::store) use crate::store::agent_admission::{
    command_ids_at, input_evidence, ADMISSION_INPUT,
};
const STARTUP_INPUT: &str = "startup_first_input";
const HOLD_FIELD: &str = "startup_command_hold";
const COMMAND_ORIGIN: &str = "startup_command_origin";

pub(in crate::store) struct StartupCommandWitness {
    pub receipt: Option<AdmissionReceipt>,
    pub hold: Option<String>,
    pub pending: bool,
}

pub(super) async fn reserve(
    store: &MongoSandboxStore,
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
    if actor.ordinary_subject() != Some(&agent.owner) {
        return Err(ApplyError::Domain(
            SandboxStoreError::FirstMessageAttributionInvalid,
        ));
    }
    let policy = store
        .resource_policies
        .find_one(doc! {"_id": sandbox.id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .as_ref()
        .map(crate::store::resource_access::read_inventory_policy)
        .transpose()
        .map_err(|error| corrupt(error.to_string()))?;
    let owner = policy.as_ref().map_or_else(
        || ResourceOwner::Person {
            subject: agent.owner.clone(),
        },
        |policy| policy.owner.clone(),
    );
    let revision = policy.as_ref().map_or(0, |policy| policy.revision);
    let startup = startup_lease(store, agent, session).await?;
    let op_id = startup.as_ref().map_or_else(
        || startup_operation_id(&admission.origin, &admission.owner, &admission.creation_key),
        |lease| lease.op_id.clone(),
    );
    let fence = startup.as_ref().map_or(1, ActiveOpLease::originating_fence);
    let (command_id, response_id) = command_ids_at(&op_id, fence, agent);
    let command = AgentCommand::message(first.text.clone());
    let request = CommandReservation {
        binding: None,
        envelope: AgentCommandEnvelope {
            continuation: None,
            schema_version: AGENT_IO_SCHEMA_VERSION,
            command_id,
            agent_id: agent.id.clone(),
            owner,
            actor,
            source: AgentCommandSource {
                kind: AgentSourceKind::Api,
                reference: op_id.clone(),
            },
            correlation_id: op_id.clone(),
            request_fingerprint: command
                .fingerprint()
                .map_err(|error| corrupt(error.to_string()))?,
            authorization: AgentAuthorizationRevision {
                authority_id: format!("agent-startup:{op_id}"),
                policy_revision: revision.max(1),
                grant_revision: None,
                replay_principal: None,
            },
            command,
        },
        key_sha256: command_key_digest(&op_id).map_err(|error| corrupt(error.to_string()))?,
        response_id: Some(response_id),
        admitted_at: admission.event_at.clone(),
        queue_deadline: "9999-12-31T23:59:59Z".to_owned(),
        queue_capacity: MAX_COMMAND_QUEUE_CAPACITY,
        expected_agent_revision: agent.revision,
        parent: SandboxMutationGuard::capture(sandbox),
        policy: ResourcePolicyFence {
            sandbox_id: sandbox.id.clone(),
            sandbox_created_at: sandbox.created_at.clone(),
            policy_revision: revision,
        },
        authority_deadline: None,
        admission_audit: None,
    };
    let result = if startup.is_some() {
        Box::pin(store.reserve_startup(session, &request, admission.admission_cause())).await
    } else {
        Box::pin(agent_commands::reserve::apply_with_cause(
            store,
            &request,
            admission.admission_cause(),
            session,
        ))
        .await
    }
    .map_err(command_error)?;
    match result {
        CommandReservationResult::Created(record) => Ok(record.receipt),
        CommandReservationResult::Existing(_) => Err(conflict()),
    }
}

pub(in crate::store) async fn startup_lease(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Option<ActiveOpLease>, ApplyError> {
    if agent.status != layer2_core::sandbox::AgentStatus::Starting {
        return Ok(None);
    }
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str(), "status": "starting"})
        .projection(doc! {"op_lease": 1})
        .session(session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(conflict)?;
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
        row.get_document("op_lease")
            .map_err(|error| corrupt(error.to_string()))?
            .clone(),
    )
    .map_err(|error| corrupt(error.to_string()))?;
    if lease.op_kind != layer2_core::sandbox::lifecycle::MajorOpKind::StartAgent {
        return Err(conflict());
    }
    Ok(Some(lease))
}

pub(super) async fn record(
    store: &MongoSandboxStore,
    agent: &Agent,
    command: Option<&AdmissionReceipt>,
    admission_input: Bson,
    fence: u64,
    session: &mut ClientSession,
) -> Result<Option<String>, ApplyError> {
    let lease = startup_lease(store, agent, session)
        .await?
        .ok_or_else(conflict)?;
    if lease.op_fence != fence {
        return Err(conflict());
    }
    let origin = doc! {
        "op_id": &lease.op_id,
        "originating_fence": i64::try_from(lease.originating_fence()).map_err(|error| corrupt(error.to_string()))?,
    };
    let encoded = record_bson(&command).map_err(corrupt)?;
    let hold = match command {
        Some(command) => command_hold(store, agent, command, true, session)
            .await
            .map_err(admission_guard_error)?,
        None => None,
    };
    let outcome = guarded_update!(
        &store.agents,
        session,
        agent.id.as_str(),
        fence,
        "starting",
        doc! {"$set": {FIELD: encoded, HOLD_FIELD: record_bson(&hold).map_err(corrupt)?,
        STARTUP_INPUT: admission_input, COMMAND_ORIGIN: origin}},
    )
    .await
    .map_err(admission_guard_error)?;
    if outcome != TransitionOutcome::Applied {
        return Err(conflict());
    }
    Ok(hold)
}

pub(in crate::store) async fn command_witness(
    store: &MongoSandboxStore,
    agent_row: &Document,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<StartupCommandWitness, GuardedWriteError> {
    let value = agent_row
        .get(FIELD)
        .ok_or_else(|| invalid("startup command evidence is absent"))?;
    let hold = agent_row
        .get(HOLD_FIELD)
        .ok_or_else(|| invalid("startup funding evidence is absent"))?;
    let input = agent_row
        .get(STARTUP_INPUT)
        .ok_or_else(|| invalid("startup prompt evidence is absent"))?;
    let original_input = agent_row
        .get(ADMISSION_INPUT)
        .ok_or_else(|| invalid("original Agent admission prompt evidence is absent"))?;
    if *original_input != Bson::Null && original_input != input {
        return Err(invalid(
            "startup prompt differs from original Agent admission",
        ));
    }
    if *value == Bson::Null {
        if *hold != Bson::Null || *input != Bson::Null {
            return Err(invalid("unexpected startup command funding"));
        }
        if startup_evidence(
            &store.agent_reuse_bindings,
            doc! {
                "agent_id": agent.id.as_str(), "startup_first_command": {"$exists": true},
            },
            session,
        )
        .projection(doc! {"_id": 1})
        .session(&mut *session)
        .await?
        .is_some()
        {
            return Err(invalid(
                "reused Agent is missing its admitted startup command",
            ));
        }
        return Ok(StartupCommandWitness {
            receipt: None,
            hold: None,
            pending: false,
        });
    }
    let input = input
        .as_document()
        .ok_or_else(|| invalid("startup prompt evidence is invalid"))?;
    let expected: AdmissionReceipt = mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|error| invalid(error.to_string()))?;
    let row = startup_evidence(
        &store.agent_commands,
        doc! {
            "_id": expected.envelope.command_id.as_str(), "agent_id": agent.id.as_str(),
        },
        session,
    )
    .session(&mut *session)
    .await?
    .ok_or_else(|| invalid("startup command is absent"))?;
    if input.get_str("command_sha256").ok() != Some(expected.envelope.request_fingerprint.as_str())
    {
        return Err(invalid("startup command payload differs from admission"));
    }
    let command = agent_commands::read_command(&row).map_err(|error| invalid(error.to_string()))?;
    let first = agent.conversation.first_message.as_ref();
    if let Some(first) = first {
        if input.get("purpose") != Some(&record_bson(&first.purpose).map_err(invalid)?)
            || input.get_str("payload_sha256").ok() != Some(first.payload_sha256.as_str())
            || input.get_bool("desktop").ok() != Some(first.desktop)
        {
            return Err(invalid(
                "retained first prompt differs from Agent admission",
            ));
        }
    }
    let origin = agent_row.get_document(COMMAND_ORIGIN).map_err(invalid)?;
    let operation = origin.get_str("op_id").map_err(invalid)?;
    let fence =
        u64::try_from(origin.get_i64("originating_fence").map_err(invalid)?).map_err(invalid)?;
    let keys = layer2_core::DeterministicKeyTree::new(agent.id.as_str(), operation, fence);
    let key = keys.supervisor_operation_key("open_agent_complete");
    let identity = doc! {"op_id": operation, "admission_key": key.as_str()};
    let (command_id, response_id) = command_ids_at(operation, fence, agent);
    let source_matches = match expected.envelope.source.kind {
        AgentSourceKind::Api => {
            expected.envelope.source.reference == operation
                && expected.envelope.actor.ordinary_subject() == Some(&agent.owner)
                && first.is_none_or(|first| {
                    first.common_binding.is_none()
                        && expected.envelope.command == AgentCommand::message(first.text.clone())
                })
        }
        AgentSourceKind::Trigger | AgentSourceKind::Onboarding => first.is_some_and(|first| {
            first.common_binding.as_ref().is_some_and(|binding| {
                binding.require_agent(agent).is_ok()
                    && binding.require_command(&command).is_ok()
                    && binding.receipt() == &expected
            })
        }),
        _ => false,
    };
    if fence == 0
        || operation.is_empty()
        || row.get_document("startup_operation").ok() != Some(&identity)
        || expected.envelope.command_id != command_id
        || expected.response_id.as_ref() != Some(&response_id)
        || command.receipt != expected
        || expected.envelope.agent_id != agent.id
        || !source_matches
    {
        return Err(invalid("startup command disagrees with its admission"));
    }
    let pending = row.get_str("status").ok() == Some("pending_startup");
    let actual_hold = command_hold(store, agent, &expected, pending, session).await?;
    if hold != &record_bson(&actual_hold).map_err(invalid)? {
        return Err(invalid("startup funding disagrees with its admission"));
    }
    Ok(StartupCommandWitness {
        receipt: Some(expected),
        hold: actual_hold,
        pending,
    })
}

async fn command_hold(
    store: &MongoSandboxStore,
    agent: &Agent,
    command: &AdmissionReceipt,
    pending: bool,
    session: &mut ClientSession,
) -> Result<Option<String>, GuardedWriteError> {
    let key = format!("command:{}", command.envelope.command_id);
    let row = startup_evidence(&store.model_budget, doc! {"_id": &key}, session)
        .session(session)
        .await?;
    let Some(row) = row else { return Ok(None) };
    let hold = row
        .get_document("record")
        .map_err(|error| invalid(error.to_string()))?;
    let reservation: layer2_core::budget::TurnReservation =
        mongodb::bson::deserialize_from_document(
            hold.get_document("reservation")
                .map_err(|error| invalid(error.to_string()))?
                .clone(),
        )
        .map_err(|error| invalid(error.to_string()))?;
    if row.get_str("_id").ok() != Some(key.as_str())
        || hold.get_str("owner").ok() != Some(agent.owner.as_str())
        || hold.get_str("agent_id").ok() != Some(agent.id.as_str())
        || reservation.policy.validate().is_err()
        || reservation.reserved_units == 0
        || (pending
            && (reservation.settled
                || reservation.stop.is_some()
                || reservation.observed != 0
                || reservation.final_usage_known
                || reservation.final_model_calls.is_some()
                || hold
                    .get("turn_sequence")
                    .is_some_and(|value| *value != Bson::Null)
                || hold
                    .get("runtime_generation")
                    .is_some_and(|value| *value != Bson::Null)))
    {
        return Err(invalid("invalid startup funding reservation"));
    }
    Ok(Some(key))
}

fn admission_guard_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(error) => corrupt(error),
    }
}

fn invalid(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}

fn corrupt(error: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error))
}

fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

pub(in crate::store) fn command_error(error: agent_commands::ApplyError) -> ApplyError {
    match error {
        agent_commands::ApplyError::Domain(error) => {
            ApplyError::Domain(agent_commands::binding::domain_error(error))
        }
        agent_commands::ApplyError::Driver(error) => ApplyError::Driver(error),
    }
}

pub(in crate::store) fn command_guard_error(
    error: agent_commands::ApplyError,
) -> GuardedWriteError {
    match error {
        agent_commands::ApplyError::Domain(error) => invalid(error.to_string()),
        agent_commands::ApplyError::Driver(error) => error.into(),
    }
}

pub(in crate::store) async fn release_matches(
    store: &MongoSandboxStore,
    agent: &Agent,
    lease: &ActiveOpLease,
    expected: &AdmissionReceipt,
    session: &mut ClientSession,
) -> Result<bool, GuardedWriteError> {
    let key = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let fence = i64::try_from(lease.op_fence).map_err(|error| invalid(error.to_string()))?;
    let Some(row) = store
        .agent_commands
        .find_one(doc! {
            "_id": expected.envelope.command_id.as_str(), "agent_id": agent.id.as_str(),
        })
        .session(session)
        .await?
    else {
        return Ok(false);
    };
    let expected_operation = doc! {"op_id": &lease.op_id, "admission_key": key.as_str()};
    Ok(
        row.get_document("startup_operation").ok() == Some(&expected_operation)
            && row.get_i64("startup_release_fence").ok() == Some(fence)
            && matches!(
                row.get_str("status"),
                Ok("queued"
                    | "running"
                    | "in_progress"
                    | "waiting_action"
                    | "completed"
                    | "failed"
                    | "cancelled"
                    | "interrupted")
            )
            && agent_commands::read_command(&row).is_ok_and(|record| &record.receipt == expected),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AdmissionPath {
    NoFirstMessage,
    Trigger,
    Onboarding,
    NonLifecycle,
}

impl AdmissionPath {
    pub(super) fn classify(admission: &AgentAdmission) -> Result<Self, SandboxStoreError> {
        let path = match () {
            _ if admission.first_message.is_none() => Self::NoFirstMessage,
            _ if matches!(admission.origin, AgentOrigin::Trigger { .. }) => Self::Trigger,
            _ if !matches!(admission.origin, AgentOrigin::Lifecycle { .. }) => Self::NonLifecycle,
            _ if admission
                .created_by
                .as_ref()
                .and_then(|actor| actor.ordinary_subject())
                == Some(&admission.owner) =>
            {
                Self::Onboarding
            }
            _ => {
                tracing::debug!(
                    "Refused lifecycle first message without trusted owner attribution"
                );
                return Err(SandboxStoreError::FirstMessageAttributionInvalid);
            }
        };
        tracing::debug!(?path, "Selected first-message admission path");
        Ok(path)
    }

    pub(super) fn attaches(self) -> bool {
        matches!(self, Self::Trigger | Self::Onboarding)
    }
}
