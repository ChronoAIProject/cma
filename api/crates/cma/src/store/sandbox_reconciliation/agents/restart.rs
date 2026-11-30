use super::ApplyError;
use layer2_core::sandbox::{
    store::{
        is_native_retirement_sandbox, SandboxRuntimeLossAgentMutation, SandboxRuntimeLossRequest,
        SandboxStoreError,
    },
    Agent, AgentStatus, AgentWorkStep, Sandbox, SandboxStatus,
};
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

use crate::store::{
    agent_control_receipt::{ControlRequest, RESTART_PREDECESSOR_FIELD},
    agent_control_transaction::{
        restart::ACTIVE_RESTART_FIELD,
        restart_cancel::TEARDOWN,
        restart_dispatch::DISPATCH_FIELD,
        restart_teardown::{self, FINISHED},
    },
    agent_log_segments::transaction_scope::TransactionScope,
    sandbox_mongo::{record_bson, signed, MongoSandboxStore},
};

/// Provider finality (or verified non-native inventory absence) is the only
/// alternative to a pinned runtime acknowledgement. This remains part of the
/// same transaction as the stopped Agent publication.
#[allow(clippy::too_many_arguments)]
pub(super) async fn restrict_to_retired_runtime_with_session(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    current: &Agent,
    change: &SandboxRuntimeLossAgentMutation,
    request: &SandboxRuntimeLossRequest,
    filter: &mut Document,
    fields: &mut Document,
    session: &mut ClientSession,
) -> Result<Option<Document>, ApplyError> {
    if !applies(sandbox, current, change) {
        return Ok(None);
    }
    let row = if current.work.step == AgentWorkStep::RestartTeardown {
        Some(
            store
                .agents
                .find_one(doc! { "_id": current.id.as_str() })
                .session(session)
                .await
                .map_err(ApplyError::Driver)?
                .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?,
        )
    } else {
        None
    };
    apply(
        sandbox,
        current,
        change,
        request,
        row.as_ref(),
        filter,
        fields,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn restrict_to_retired_runtime_scoped(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    current: &Agent,
    change: &SandboxRuntimeLossAgentMutation,
    request: &SandboxRuntimeLossRequest,
    filter: &mut Document,
    fields: &mut Document,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<Document>, ApplyError> {
    if !applies(sandbox, current, change) {
        return Ok(None);
    }
    let row = if current.work.step == AgentWorkStep::RestartTeardown {
        Some(
            scope
                .find_one(&store.agents, doc! { "_id": current.id.as_str() })
                .await
                .map_err(ApplyError::Driver)?
                .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?,
        )
    } else {
        None
    };
    apply(
        sandbox,
        current,
        change,
        request,
        row.as_ref(),
        filter,
        fields,
    )
}

fn applies(sandbox: &Sandbox, current: &Agent, change: &SandboxRuntimeLossAgentMutation) -> bool {
    sandbox.status == SandboxStatus::Retiring
        && change.agent.status == AgentStatus::Stopped
        && matches!(
            current.work.step,
            AgentWorkStep::RestartConversation | AgentWorkStep::RestartTeardown
        )
}

fn apply(
    sandbox: &Sandbox,
    current: &Agent,
    change: &SandboxRuntimeLossAgentMutation,
    request: &SandboxRuntimeLossRequest,
    row: Option<&Document>,
    filter: &mut Document,
    fields: &mut Document,
) -> Result<Option<Document>, ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    if !request.native_retirement_finality && is_native_retirement_sandbox(sandbox) {
        return Err(conflict());
    }
    let binding = request.expected_runtime.as_ref().ok_or_else(conflict)?;
    let boot = binding.boot_id.as_ref().ok_or_else(conflict)?;
    let generation = binding
        .provision_generation
        .and_then(|value| i64::try_from(value).ok())
        .ok_or_else(conflict)?;
    let home_identity = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .and_then(|home| home.identity().ok())
        .ok_or_else(conflict)?;
    if current.work.step == AgentWorkStep::RestartTeardown {
        let row = row.ok_or_else(conflict)?;
        let (teardown, operation) =
            restart_teardown::read(row, current).map_err(ApplyError::Domain)?;
        let pin = &teardown.acceptance.source.runtime;
        if pin.boot_id != *boot
            || Some(pin.runtime.generation) != binding.provision_generation
            || pin.runtime.sandbox_id != current.sandbox_id.as_str()
            || pin.runtime.home_identity != home_identity
        {
            return Err(conflict());
        }
        filter.insert(TEARDOWN, row.get(TEARDOWN).ok_or_else(conflict)?.clone());
        filter.insert(
            ACTIVE_RESTART_FIELD,
            row.get(ACTIVE_RESTART_FIELD).ok_or_else(conflict)?.clone(),
        );
        filter.insert(
            DISPATCH_FIELD,
            row.get(DISPATCH_FIELD).ok_or_else(conflict)?.clone(),
        );
        filter.insert(
            RESTART_PREDECESSOR_FIELD,
            row.get(RESTART_PREDECESSOR_FIELD)
                .ok_or_else(conflict)?
                .clone(),
        );
        let kind = if request.native_retirement_finality {
            "native_retirement_finality"
        } else {
            "non_native_retirement_inventory"
        };
        let settled = doc! {
            "operation_id": operation.id(),
            "proof": doc! {
                "kind": kind,
                "runtime": record_bson(pin)
                    .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?,
                "sandbox_revision": signed(sandbox.revision, "retired restart sandbox revision")
                    .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?,
            },
            "revision": signed(change.agent.revision, "retired restart revision")
                .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?,
        };
        fields.insert(FINISHED, settled);
        if let ControlRequest::Stop(stop) = &operation.request {
            if change.agent.stop_reason.as_ref() == Some(&stop.reason) {
                let witness_revision = row
                    .get_document(TEARDOWN)
                    .map_err(|_| conflict())?
                    .get_i64("revision")
                    .map_err(|_| conflict())?;
                fields.extend(
                    operation
                        .receipt_at(witness_revision)
                        .map_err(|_| conflict())?,
                );
            }
        }
    } else {
        filter.extend(doc! {
            "control_restart_active_v1.source.runtime.boot_id": boot,
            "control_restart_active_v1.source.runtime.runtime.generation": generation,
            "control_restart_active_v1.source.runtime.runtime.sandbox_id": current.sandbox_id.as_str(),
            "control_restart_active_v1.source.runtime.runtime.home_identity": &home_identity,
            TEARDOWN: { "$exists": false },
        });
    }
    Ok(Some(doc! {
        ACTIVE_RESTART_FIELD: "",
        DISPATCH_FIELD: "",
        TEARDOWN: "",
        RESTART_PREDECESSOR_FIELD: "",
    }))
}
