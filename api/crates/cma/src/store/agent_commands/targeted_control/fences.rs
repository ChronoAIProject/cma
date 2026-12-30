use cma_core_store::command_reservation_fence::rules::write_matched;
use cma_core_store::targeted_control_fence::{
    advance_response_fence, fence_resources,
    rules::{output_fence, ResourceFence, RevisionMode},
};
use layer2_core::sandbox::agent_io::{
    validate_command_reservation_policy, AdmittedAgentCommand, CommandLedgerError,
    TargetedControlReservation,
};
use layer2_core::sandbox::{Agent, Sandbox};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::super::{control_resources::TargetRows, ApplyError};
use super::trace_rejection;
use crate::store::agent_capacity_recovery::source::envelope_filter;
use crate::store::sandbox_mongo::{
    record_bson, signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};

pub(super) async fn current(
    store: &MongoSandboxStore,
    request: &TargetedControlReservation,
    session: &mut ClientSession,
) -> Result<(Agent, Document, Sandbox, Option<u64>, bool, TargetRows), ApplyError> {
    store
        .bindings
        .conversation_authority(request.command.binding.as_ref(), session)
        .await?;
    let (agent_row, agent, parent, policy_row, commands) = super::super::control_resources::read(
        store,
        &request.command.envelope.agent_id,
        Some(request),
        session,
    )
    .await?;
    let text_floor = request
        .permits_observed_output_advance()
        .then(|| {
            crate::store::cancel_output_revisions::floor(
                &agent_row,
                &agent,
                request.target.turn_sequence,
            )
        })
        .flatten();
    use layer2_core::sandbox::agent_io::ControlRevisionPolicy;
    let presentation = request
        .permits_cancel_output_advance()
        .then(|| {
            crate::store::cancel_output_revisions::presentation_floor(
                &agent_row,
                &agent,
                request.target.turn_sequence,
            )
        })
        .flatten();
    let mode = match request.revision_policy {
        ControlRevisionPolicy::PublicCancel => RevisionMode::PublicCancel,
        ControlRevisionPolicy::PairedInterrupt => RevisionMode::PairedInterrupt,
        ControlRevisionPolicy::Exact => RevisionMode::Exact,
    };
    let observed = output_fence(
        mode,
        text_floor,
        presentation,
        request.observed_agent_revision,
        agent.revision,
    );
    request.validate_current_with_output_advance(&agent, &parent, observed.observed_advance)?;
    let policy = policy_row
        .as_ref()
        .map(crate::store::resource_access::read_inventory_policy)
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt)?;
    validate_command_reservation_policy(&request.command, &parent, policy.as_ref())?;
    Ok((
        agent,
        agent_row,
        parent,
        observed.fresh_floor,
        observed.has_presentation,
        commands,
    ))
}

pub(super) async fn resources(
    store: &MongoSandboxStore,
    request: &TargetedControlReservation,
    agent: &Agent,
    agent_row: &Document,
    parent: &Sandbox,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    fence_resources(session, |session, resource| async move {
        match resource {
            ResourceFence::Agent => {
                let mut agent_filter = envelope_filter(agent, agent_row).map_err(|_| {
                    trace_rejection(
                        request,
                        "resources_agent",
                        CommandLedgerError::Corrupt.into(),
                    )
                })?;
                agent_filter.insert("record.created_at", &agent.created_at);
                let result = store
                    .agents
                    .update_one(
                        agent_filter,
                        doc! { "$inc": { "agent_command_admission_fence": 1_i64 } },
                    )
                    .session(&mut *session)
                    .await
                    .map_err(|error| trace_rejection(request, "resources_agent", error.into()))?;
                if !write_matched(result.matched_count) {
                    return Err(trace_rejection(
                        request,
                        "resources_agent",
                        CommandLedgerError::Conflict.into(),
                    ));
                }
            }
            ResourceFence::Sandbox => {
                let parent_revision = signed(parent.revision, "resource revision")
                    .map_err(|_| CommandLedgerError::Corrupt)?;
                let result = store
                    .sandboxes
                    .update_one(
                        crate::store::work_schema::query(doc! {
                            "_id": parent.id.as_str(),
                            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                            "revision": parent_revision,
                            "record.created_at": &parent.created_at,
                        }),
                        doc! { "$inc": { "agent_command_admission_fence": 1_i64 } },
                    )
                    .session(&mut *session)
                    .await
                    .map_err(|error| trace_rejection(request, "resources_parent", error.into()))?;
                if !write_matched(result.matched_count) {
                    return Err(trace_rejection(
                        request,
                        "resources_parent",
                        CommandLedgerError::Conflict.into(),
                    ));
                }
            }
        }
        Ok(session)
    })
    .await
}

pub(super) fn response(
    response: &AdmittedAgentCommand,
    row: &Document,
) -> Result<(u64, Document), ApplyError> {
    let next = advance_response_fence(row).ok_or(CommandLedgerError::Corrupt)?;
    let revision =
        signed(response.revision, "response revision").map_err(|_| CommandLedgerError::Corrupt)?;
    let dispatch = record_bson(&response.work.dispatch).map_err(|_| CommandLedgerError::Corrupt)?;
    let filter = doc! {
        "_id": response.receipt.envelope.command_id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": revision,
        "agent_id": response.receipt.envelope.agent_id.as_str(),
        "response_id": response.receipt.response_id.as_ref().map(|id| id.as_str()),
        "record.work.dispatch": dispatch,
    };
    Ok((next, filter))
}
