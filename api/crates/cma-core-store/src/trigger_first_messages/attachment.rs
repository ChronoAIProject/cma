//! Admit a first message as the command of its Agent, and bind both to each other for good.
use cma_kit_mongo::{majority_collection, record_bson, signed};
use layer2_core::{
    admission::AdmissionCause,
    ids::{AgentCommandId, AgentResponseId},
    resource_access::{ResourceOwner, ResourcePolicyFence},
    sandbox::{
        agent_io::{
            AdmittedAgentCommand, CommandLedgerError, CommandReservation, CommandReservationResult,
            TriggerFirstMessageBinding,
        },
        store::{AgentAdmission, SandboxStoreError},
        Agent, Sandbox,
    },
    trigger_domain::{Launch, LaunchInputProtocol},
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use super::{
    binding_document, collection, named_binding, parent_policy, replay, BindingRows,
    TRIGGER_BINDING_FIELD,
};
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_admission::{
        command_ids_at,
        first_command::{
            reservation_answer,
            rules::{first_reservation, newly_reserved},
            startup_lease, ReservationWork,
        },
    },
    agent_admission_errors::{helper_error::HelperError, ApplyError},
    create_rollback::startup_operation_id,
    guarded::TransitionOutcome,
    guarded_update,
};

#[doc(hidden)]
pub mod rules;
use rules::{attachment_step, next_launch_revision, same_startup, AttachmentStep};

/// What the attachment of a first message borrows from the application.
pub struct AttachmentWork<'c, S> {
    pub reservation: ReservationWork<'c, S>,
    pub binding: BindingRows<'c>,
    pub sandboxes: &'c Collection<Document>,
    pub read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
}

/// It shares the transaction that creates or reuses the Agent, after the Agent is written.
// formal: core — Bind the first message of an Agent to one new command. | MongoDB driver, Layer 2 binding and the application's reservations | Reserve the command, store the binding, and name it on the Agent and on a Launch with an input protocol, in this order. A message that is bound already is only proved again. Also decided by trigger_first_messages::attachment::rules::same_startup, agent_admission::first_command::rules::first_reservation. | trigger_first_messages::attachment::rules::attachment_step
pub async fn attach<S>(
    work: AttachmentWork<'_, S>,
    launch: Option<&Launch>,
    admission: &AgentAdmission,
    agent: &mut Agent,
    startup_fence: Option<u64>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let has_message = agent.conversation.first_message.is_some();
    match attachment_step(has_message, named_binding(agent).is_some()) {
        AttachmentStep::Nothing => return Ok(()),
        AttachmentStep::Prove => {
            replay::require_command(work.binding, agent, session, false).await?;
            return Ok(());
        }
        AttachmentStep::Bind => {}
    }
    let (parent, owner, fence) = read_parent(&work, agent, session).await?;
    let startup = startup_lease(work.reservation.agents, agent, session).await?;
    if !same_startup(startup.as_ref().map(|lease| lease.op_fence), startup_fence) {
        return Err(conflict());
    }
    let named = first_reservation(
        startup.as_ref().map(|lease| lease.originating_fence()),
        None,
    );
    let operation = startup.map_or_else(
        || startup_operation_id(&admission.origin, &admission.owner, &admission.creation_key),
        |lease| lease.op_id,
    );
    let ids = command_ids_at(&operation, named.fence, agent);
    let prepared = prepare(launch, admission, agent, &parent, (owner, fence), ids);
    let (mut binding, request) = prepared.map_err(corrupt)?;
    let reserve = if named.waits {
        work.reservation.reserve_startup
    } else {
        work.reservation.reserve
    };
    let cause = AdmissionCause::Continuation;
    let reserved = reserve(work.reservation.store, &request, cause, session).await?;
    binding
        .bind_receipt(&new_command(reserved)?)
        .map_err(corrupt)?;
    collection(work.binding.database)
        .insert_one(binding_document(&binding)?)
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    name_on_agent(
        work.reservation.agents,
        agent,
        &binding,
        startup_fence,
        session,
    )
    .await?;
    if let Some(launch) = launch {
        if let Some(protocol) = &launch.input_protocol {
            name_on_launch(work.binding, launch, protocol, &binding, session).await?;
        }
    }
    let message = agent.conversation.first_message.as_mut();
    message.ok_or_else(conflict)?.common_binding = Some(binding);
    Ok(())
}

// formal: core — Read the Sandbox of an Agent with its owner and its policy. | MongoDB driver and the application's row readers | A missing Sandbox is not found, and a missing policy leaves the Sandbox to its own owner. | trigger_first_messages::rules::policy_revision
async fn read_parent<S>(
    work: &AttachmentWork<'_, S>,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<(Sandbox, ResourceOwner, ResourcePolicyFence), ApplyError> {
    let row = work
        .sandboxes
        .find_one(doc! {"_id": agent.sandbox_id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    let parent = (work.read_sandbox)(&row.ok_or(SandboxStoreError::NotFound)?)?;
    let row = work
        .reservation
        .policies
        .find_one(doc! {"_id": parent.id.as_str()})
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    let policy = row.as_ref().map(work.reservation.read_policy).transpose();
    let (owner, fence) = parent_policy(&parent, policy.map_err(corrupt)?.as_ref());
    Ok((parent, owner, fence))
}

// formal: blocked — Prepare the binding and the command of a first message. | Layer 2 binding | No choice here. A Launch prepares its own, and an admission without a Launch is an onboarding. | trigger_first_message_attachment::an_onboarding_message_is_bound_in_one_order
fn prepare(
    launch: Option<&Launch>,
    admission: &AgentAdmission,
    agent: &Agent,
    parent: &Sandbox,
    (owner, fence): (ResourceOwner, ResourcePolicyFence),
    ids: (AgentCommandId, AgentResponseId),
) -> Result<(TriggerFirstMessageBinding, CommandReservation), CommandLedgerError> {
    match launch {
        Some(launch) => {
            TriggerFirstMessageBinding::prepare(launch, admission, agent, parent, fence, owner, ids)
        }
        None => TriggerFirstMessageBinding::prepare_onboarding(
            admission, agent, parent, fence, owner, ids,
        ),
    }
}

#[doc(hidden)]
// formal: core — Hand out a new command only. | Layer 2 reservation result | An earlier command of the same key is a conflict, because this message has no binding yet. | agent_admission::first_command::rules::newly_reserved
pub fn new_command(result: CommandReservationResult) -> Result<AdmittedAgentCommand, ApplyError> {
    let command = newly_reserved(reservation_answer(result)).map_err(|_| conflict())?;
    Ok(*command)
}

// formal: core — Name the binding on the row of its Agent. | MongoDB driver | A startup writes under its own fence, and every other admission at the read revision and only where no binding stands. | agent_access_requests::worker_rules::exactly_one_match
async fn name_on_agent(
    agents: &Collection<Document>,
    agent: &Agent,
    binding: &TriggerFirstMessageBinding,
    startup_fence: Option<u64>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let update = doc! {"$set": {TRIGGER_BINDING_FIELD: record_bson(binding).map_err(corrupt)?}};
    if let Some(fence) = startup_fence {
        let id = agent.id.as_str();
        let written = guarded_update!(agents, session, id, fence, "starting", update)
            .await
            .map_err(HelperError::from)?;
        if written != TransitionOutcome::Applied {
            return Err(conflict());
        }
        return Ok(());
    }
    let unnamed = doc! {
        "_id": agent.id.as_str(),
        "revision": i64::try_from(agent.revision).map_err(corrupt)?,
        TRIGGER_BINDING_FIELD: {"$exists": false},
    };
    let written = agents
        .update_one(unnamed, update)
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    require_one(written.matched_count)
}

// formal: core — Name the binding on its Launch, and move the Launch to its next revision. | MongoDB driver and BSON | Only the read revision with the same input protocol and without a binding is changed. Also decided by agent_access_requests::worker_rules::exactly_one_match. | trigger_first_messages::attachment::rules::next_launch_revision
async fn name_on_launch(
    rows: BindingRows<'_>,
    launch: &Launch,
    protocol: &LaunchInputProtocol,
    binding: &TriggerFirstMessageBinding,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let launches: Collection<Document> = majority_collection(rows.database, "trigger_launches");
    let revision = signed(launch.revision, "Launch revision").map_err(corrupt)?;
    let next = next_launch_revision(revision).ok_or_else(conflict)?;
    let unnamed = doc! {
        "_id": launch.id.as_str(),
        "revision": revision,
        "trigger_input_binding_sha256": {"$exists": false},
        "trigger_input_protocol": record_bson(protocol).map_err(corrupt)?,
    };
    let named = doc! {"$set": {
        "trigger_input_binding_sha256": binding.digest().map_err(corrupt)?,
        "revision": next,
        "record.revision": next,
    }};
    let written = launches
        .update_one(unnamed, named)
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    require_one(written.matched_count)
}

// formal: core — Refuse an update that has matched no row. | MongoDB driver result | A missing row is a conflict with another change. | agent_access_requests::worker_rules::exactly_one_match
fn require_one(matched: u64) -> Result<(), ApplyError> {
    if exactly_one_match(matched) {
        Ok(())
    } else {
        Err(conflict())
    }
}

// formal: no decision — Name the conflict of an admission.
fn conflict() -> ApplyError {
    SandboxStoreError::Conflict.into()
}

// formal: no decision — Report damaged admission data with its own text.
fn corrupt(error: impl std::fmt::Display) -> ApplyError {
    super::corrupt(error).into()
}
