use super::ApplyError;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::{
        is_native_retirement_sandbox, SandboxRuntimeLossAgentMutation, SandboxRuntimeLossRequest,
        SandboxStoreError,
    },
    Agent, AgentStatus, Sandbox, SandboxStatus,
};
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

use crate::store::{
    agent_control_receipt::RESTART_PREDECESSOR_FIELD,
    agent_control_transaction::{restart::ACTIVE_RESTART_FIELD, restart_dispatch::DISPATCH_FIELD},
    agent_log_segments::transaction_scope::TransactionScope,
    sandbox_mongo::MongoSandboxStore,
};

pub(super) struct RetiredRestartSettlement {
    pub(super) agent: Agent,
    pub(super) unset: Document,
}

/// Provider finality (or verified non-native inventory absence) is the only
/// alternative to a pinned runtime acknowledgement. This remains part of the
/// same transaction as the stopped Agent publication.
pub(super) async fn prepare_retired_runtime_with_session(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    current: &Agent,
    change: &SandboxRuntimeLossAgentMutation,
    request: &SandboxRuntimeLossRequest,
    filter: &mut Document,
    session: &mut ClientSession,
) -> Result<Option<RetiredRestartSettlement>, ApplyError> {
    if !applies(sandbox, current, change) {
        return Ok(None);
    }
    let row = store
        .agents
        .find_one(doc! { "_id": current.id.as_str() })
        .session(session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    apply(sandbox, current, change, request, &row, filter)
}

pub(super) async fn prepare_retired_runtime_scoped(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    current: &Agent,
    change: &SandboxRuntimeLossAgentMutation,
    request: &SandboxRuntimeLossRequest,
    filter: &mut Document,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<RetiredRestartSettlement>, ApplyError> {
    if !applies(sandbox, current, change) {
        return Ok(None);
    }
    let row = scope
        .find_one(&store.agents, doc! { "_id": current.id.as_str() })
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    apply(sandbox, current, change, request, &row, filter)
}

fn applies(sandbox: &Sandbox, current: &Agent, change: &SandboxRuntimeLossAgentMutation) -> bool {
    sandbox.status == SandboxStatus::Retiring
        && change.agent.status == AgentStatus::Stopped
        && current.status == AgentStatus::Restarting
}

fn apply(
    sandbox: &Sandbox,
    current: &Agent,
    change: &SandboxRuntimeLossAgentMutation,
    request: &SandboxRuntimeLossRequest,
    row: &Document,
    filter: &mut Document,
) -> Result<Option<RetiredRestartSettlement>, ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let stored_lease = row.get("op_lease").ok_or_else(conflict)?;
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_bson(stored_lease.clone())
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    // A rollback ends with the receipt of its own Stop, never with the Sandbox.
    if lease.op_kind != MajorOpKind::RestartAgent || lease.phase == OpExecPhase::FencingRollback {
        return Err(conflict());
    }
    filter.insert("op_lease", stored_lease.clone());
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
    filter.extend(doc! {
        "control_restart_active_v1.source.runtime.boot_id": boot,
        "control_restart_active_v1.source.runtime.runtime.generation": generation,
        "control_restart_active_v1.source.runtime.runtime.sandbox_id": current.sandbox_id.as_str(),
        "control_restart_active_v1.source.runtime.runtime.home_identity": &home_identity,
        "control_restart_teardown_v1": { "$exists": false },
    });
    Ok(Some(RetiredRestartSettlement {
        agent: change.agent.clone(),
        unset: doc! {
            ACTIVE_RESTART_FIELD: "",
            DISPATCH_FIELD: "",
            RESTART_PREDECESSOR_FIELD: "",
        },
    }))
}

#[cfg(test)]
#[path = "restart_tests.rs"]
mod tests;
