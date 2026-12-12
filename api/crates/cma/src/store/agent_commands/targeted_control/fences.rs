use layer2_core::sandbox::agent_io::{
    validate_command_reservation_policy, AdmittedAgentCommand, CommandLedgerError,
    TargetedControlReservation,
};
use layer2_core::sandbox::{Agent, Sandbox};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

use super::super::ApplyError;
use super::trace_rejection;
use crate::store::agent_capacity_recovery::source::fence_filter;
use crate::store::agent_log_integrity::TransactionLogError;
use crate::store::agents::read_agent;
use crate::store::sandbox_mongo::{
    record_bson, signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};
use crate::store::sandboxes::read_sandbox;

pub(super) async fn current(
    store: &MongoSandboxStore,
    request: &TargetedControlReservation,
    session: &mut ClientSession,
) -> Result<(Agent, Sandbox, Option<u64>, bool), ApplyError> {
    store
        .bindings
        .conversation_authority(request.command.binding.as_ref(), session)
        .await?;
    let agent_row = store
        .agents
        .find_one(doc! { "_id": request.command.envelope.agent_id.as_str() })
        .session(&mut *session)
        .await?
        .ok_or(CommandLedgerError::NotFound)?;
    let agent = read_agent(&agent_row).map_err(|_| CommandLedgerError::Corrupt)?;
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
    let earliest = |a: Option<u64>, b: Option<u64>| a.into_iter().chain(b).min();
    let observed_floor = earliest(text_floor, presentation);
    let parent = store
        .sandboxes
        .find_one(doc! { "_id": agent.sandbox_id.as_str() })
        .session(&mut *session)
        .await?
        .as_ref()
        .map(read_sandbox)
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt)?
        .ok_or(CommandLedgerError::NotFound)?;
    request.validate_current_with_output_advance(
        &agent,
        &parent,
        observed_floor.is_some_and(|floor| {
            (floor..agent.revision).contains(&request.observed_agent_revision)
        }),
    )?;
    let policy = store
        .resource_policies
        .find_one(doc! { "_id": parent.id.as_str() })
        .session(&mut *session)
        .await?
        .as_ref()
        .map(crate::store::resource_access::read_inventory_policy)
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt)?;
    validate_command_reservation_policy(&request.command, &parent, policy.as_ref())?;
    let fresh_floor = match request.revision_policy {
        ControlRevisionPolicy::PublicCancel => earliest(text_floor, presentation),
        ControlRevisionPolicy::PairedInterrupt => presentation,
        ControlRevisionPolicy::Exact => None,
    };
    Ok((agent, parent, fresh_floor, presentation.is_some()))
}

pub(super) async fn resources(
    store: &MongoSandboxStore,
    request: &TargetedControlReservation,
    agent: &Agent,
    parent: &Sandbox,
    preserve_presentation: bool,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let mut agent_filter = fence_filter(store, agent, session).await.map_err(|error| {
        trace_rejection(
            request,
            "resources_agent",
            match error {
                TransactionLogError::Domain(_) => ApplyError::Domain(CommandLedgerError::Corrupt),
                TransactionLogError::Driver(error) => ApplyError::Driver(error),
            },
        )
    })?;
    agent_filter.insert("record.created_at", &agent.created_at);
    let mut increments = doc! { "agent_command_admission_fence": 1_i64 };
    if preserve_presentation {
        increments.insert(
            crate::store::cancel_output_revisions::PRESENTATION_FENCE,
            1_i64,
        );
    }
    let result = store
        .agents
        .update_one(agent_filter, doc! { "$inc": increments })
        .session(&mut *session)
        .await
        .map_err(|error| trace_rejection(request, "resources_agent", error.into()))?;
    if result.matched_count != 1 {
        return Err(trace_rejection(
            request,
            "resources_agent",
            CommandLedgerError::Conflict.into(),
        ));
    }
    let parent_revision =
        signed(parent.revision, "resource revision").map_err(|_| CommandLedgerError::Corrupt)?;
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
    if result.matched_count != 1 {
        return Err(trace_rejection(
            request,
            "resources_parent",
            CommandLedgerError::Conflict.into(),
        ));
    }
    Ok(())
}

pub(super) async fn response(
    store: &MongoSandboxStore,
    response: &AdmittedAgentCommand,
    row: &Document,
    session: &mut ClientSession,
) -> Result<u64, ApplyError> {
    let previous = match row.get("explicit_control_admission_fence") {
        None => 0,
        Some(Bson::Int64(value)) if *value > 0 => *value,
        _ => return Err(CommandLedgerError::Corrupt.into()),
    };
    let next = previous.checked_add(1).ok_or(CommandLedgerError::Corrupt)?;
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
    let result = store
        .agent_commands
        .update_one(
            filter,
            doc! {"$inc": {"explicit_control_admission_fence": 1_i64}},
        )
        .session(&mut *session)
        .await?;
    if result.matched_count != 1 {
        return Err(CommandLedgerError::Conflict.into());
    }
    Ok(next as u64)
}
