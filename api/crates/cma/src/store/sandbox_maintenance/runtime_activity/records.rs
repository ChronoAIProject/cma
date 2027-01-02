use std::collections::BTreeMap;

use cma_pools::runtime_activity_lease_policy::{
    valid_runtime_activity_lease, ActivityLeaseSubject,
};
use cma_pools::runtime_activity_update_settlement::{
    runtime_activity_update_settled, RuntimeActivityUpdateLease, RuntimeActivityUpdateReceipt,
};
use mongodb::bson::{Bson, Document};

use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{AgentStatus, SandboxStatus, WorkspaceStatus};

pub(super) fn get<'a>(row: &'a Document, path: &str) -> Option<&'a Bson> {
    let (first, rest) = path.split_once('.').unwrap_or((path, ""));
    let value = row.get(first)?;
    if rest.is_empty() {
        Some(value)
    } else {
        get(value.as_document()?, rest)
    }
}

pub(super) fn text<'a>(row: &'a Document, path: &str) -> Result<&'a str, ApplyError> {
    get(row, path)
        .and_then(Bson::as_str)
        .filter(|value| {
            !value.is_empty() && value.len() <= 2048 && !value.chars().any(char::is_control)
        })
        .ok_or_else(invalid)
}

pub(super) fn number(row: &Document, path: &str) -> Result<u64, ApplyError> {
    match get(row, path) {
        Some(Bson::Int64(value)) => u64::try_from(*value).map_err(|_| invalid()),
        Some(Bson::Int32(value)) => u64::try_from(*value).map_err(|_| invalid()),
        _ => Err(invalid()),
    }
}

pub(super) fn present(row: &Document, path: &str) -> bool {
    !matches!(get(row, path), None | Some(Bson::Null))
}

pub(super) fn same(row: &Document, envelope: &str, record: &str) -> Result<(), ApplyError> {
    if get(row, envelope).is_none() || get(row, envelope) != get(row, record) {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn record(row: &Document, active: bool) -> Result<RuntimeActivityRecord, ApplyError> {
    let metadata_sha256 = layer2_core::profiles::content_digest(row).map_err(|_| invalid())?;
    let mut counters = BTreeMap::new();
    for (field, counter) in [
        ("desktop_activity_fence", RuntimeActivityCounter::Desktop),
        (
            "agent_command_admission_fence",
            RuntimeActivityCounter::CommandAdmission,
        ),
        (
            "agent_conversation_admission_fence",
            RuntimeActivityCounter::ConversationAdmission,
        ),
        (
            "agent_conversation_reopen_fence",
            RuntimeActivityCounter::ConversationReopen,
        ),
        (
            "workspace_admission_fence",
            RuntimeActivityCounter::WorkspaceAdmission,
        ),
        (
            "owned_workspace_admission_fence",
            RuntimeActivityCounter::OwnedWorkspaceAdmission,
        ),
        (
            "sandbox_maintenance_fence",
            RuntimeActivityCounter::Maintenance,
        ),
        ("work_next_fence", RuntimeActivityCounter::WorkNextFence),
        ("last_order", RuntimeActivityCounter::CommandLastOrder),
        ("next_fence", RuntimeActivityCounter::CommandNextFence),
        (
            "projection_through",
            RuntimeActivityCounter::LogProjectionThrough,
        ),
    ] {
        counters.insert(
            counter,
            row.get(field).map(|_| number(row, field)).transpose()?,
        );
    }
    if row.contains_key("resource_share_guard") {
        number(row, "resource_share_guard")?;
    }
    let result = RuntimeActivityRecord {
        id: text(row, "_id")?.into(),
        metadata_sha256,
        revision: row
            .get("revision")
            .map(|_| number(row, "revision"))
            .transpose()?,
        last_seq: row
            .get("last_seq")
            .map(|_| number(row, "last_seq"))
            .transpose()?,
        counters,
        active,
    };
    result.validate().map_err(ApplyError::Domain)?;
    Ok(result)
}

pub(super) fn aggregate(
    row: &Document,
    id: &SandboxId,
    agent: bool,
) -> Result<RuntimeActivityRecord, ApplyError> {
    if agent {
        crate::store::agent_log_segments::require_agent_version(row).map_err(|_| invalid())?;
    } else {
        crate::store::work_schema::require(row).map_err(|_| invalid())?;
    }
    for (envelope, field) in [
        ("_id", "record.id"),
        ("revision", "record.revision"),
        ("status", "record.status"),
    ] {
        same(row, envelope, field)?;
    }
    if row.contains_key("sandbox_id") {
        same(row, "sandbox_id", "record.sandbox_id")?;
        if text(row, "sandbox_id")? != id.as_str() {
            return Err(invalid());
        }
    } else if text(row, "_id")? != id.as_str() {
        return Err(invalid());
    }
    if layer2_core::seconds_from_rfc3339(text(row, "record.created_at")?).is_none() {
        return Err(invalid());
    }
    if number(row, "record.work.next_fence")? == 0 {
        return Err(invalid());
    }
    let expiry = get(row, "record.work.lease.expires_at").unwrap_or(&Bson::Null);
    if get(row, "work_lease_expires_at") != Some(expiry)
        || (present(row, "record.work.lease")
            && (layer2_core::seconds_from_rfc3339(text(row, "record.work.lease.expires_at")?)
                .is_none()
                || number(row, "record.work.lease.fence")? == 0
                || number(row, "record.work.lease.fence")?
                    >= number(row, "record.work.next_fence")?))
    {
        return Err(invalid());
    }
    let ordinary_work =
        row.get_bool("work_pending").map_err(|_| invalid())? || present(row, "record.work.lease");
    let status = get(row, "status").ok_or_else(invalid)?.clone();
    let active = if agent {
        let status = mongodb::bson::deserialize_from_bson(status).map_err(|_| invalid())?;
        agent_activity(row, status)?
    } else if row.contains_key("sandbox_id") {
        let status: WorkspaceStatus =
            mongodb::bson::deserialize_from_bson(status).map_err(|_| invalid())?;
        same(row, "next_worktree_number", "record.next_worktree_number")?;
        numbered_lease(row, ActivityLeaseSubject::Workspace)?;
        matches!(
            status,
            WorkspaceStatus::Preparing | WorkspaceStatus::Removing
        )
    } else {
        let status = mongodb::bson::deserialize_from_bson(status).map_err(|_| invalid())?;
        sandbox_activity(row, status)?
    };
    record(row, ordinary_work || active)
}

// formal: blocked — Decode and qualify the observed numbered operation lease. | BSON and persisted lease decoding | valid_runtime_activity_lease receives the actual decoded kind, fences and times. The Agent-only high-water read stays at the BSON boundary. | store::sandbox_maintenance::runtime_activity::mongo_tests::lease::observer_requires_exact_ready_settlement_for_retained_sandbox_operations
fn numbered_lease(
    row: &Document,
    subject: ActivityLeaseSubject,
) -> Result<Option<ActiveOpLease>, ApplyError> {
    let value = match row.get("op_lease") {
        None | Some(Bson::Null) => return Ok(None),
        // Startup settlement retains the high-water fence for the next admission.
        Some(Bson::Document(fence))
            if matches!(subject, ActivityLeaseSubject::Agent)
                && fence.len() == 1
                && number(fence, "op_fence")? > 0 =>
        {
            return Ok(None);
        }
        Some(value @ Bson::Document(_)) => value,
        Some(_) => return Err(invalid()),
    };
    let lease: ActiveOpLease =
        mongodb::bson::deserialize_from_bson(value.clone()).map_err(|_| invalid())?;
    text(row, "op_lease.op_id")?;
    text(row, "op_lease.owner_member")?;
    if !valid_runtime_activity_lease(
        subject,
        lease.op_kind,
        lease.op_fence,
        lease.originating_fence(),
        lease.lease_until_ms,
        lease.deadline_at_ms,
    ) {
        return Err(invalid());
    }
    Ok(Some(lease))
}

fn sandbox_activity(row: &Document, status: SandboxStatus) -> Result<bool, ApplyError> {
    let lease = numbered_lease(row, ActivityLeaseSubject::Sandbox)?;
    if present(row, "pending_followup_update") {
        text(row, "pending_followup_update")?;
        if !matches!(status, SandboxStatus::Active | SandboxStatus::Reviving)
            || lease.is_none_or(|lease| lease.op_kind != MajorOpKind::ReviveSandbox)
        {
            return Err(invalid());
        }
        return Ok(true);
    }
    // Retries and rollback keep the parent active until terminal publication
    // records the admitted update target and stamp under the retained fence.
    let moving = !matches!(
        status,
        SandboxStatus::Active
            | SandboxStatus::Paused
            | SandboxStatus::Failed
            | SandboxStatus::Retired
    );
    Ok(moving
        || lease.is_some_and(|lease| {
            lease.op_kind == MajorOpKind::UpdateSandboxImage
                && !image_update_settled(row, status, &lease)
        }))
}

// formal: blocked — Read the stored settlement fields and check the exact numbered update. | BSON getters and stored enum decoding | runtime_activity_update_settled uses the original lease and committed receipts. | store::sandbox_maintenance::runtime_activity::tests::active_sandbox_is_quiet_only_after_exact_update_settlement_and_no_pending_work
fn image_update_settled(row: &Document, status: SandboxStatus, lease: &ActiveOpLease) -> bool {
    let rollback = get(row, "op_image_update_result.rollback").and_then(Bson::as_bool);
    let lease = RuntimeActivityUpdateLease {
        phase: lease.phase,
        operation_id: lease.op_id.as_str(),
        fence: lease.op_fence,
        originating_fence: lease.originating_fence(),
    };
    let receipt = RuntimeActivityUpdateReceipt {
        committed_phase: get(row, "op_committed_phase")
            .cloned()
            .and_then(|value| mongodb::bson::deserialize_from_bson(value).ok()),
        terminal_fence: number(row, "op_terminal_result.op_fence").ok(),
        target_operation_id: text(row, "op_image_update_target.operation_id").ok(),
        target_originating_fence: number(row, "op_image_update_target.origin_fence").ok(),
        result_originating_fence: number(row, "op_image_update_result.origin_fence").ok(),
        target_image: text(row, "op_image_update_target.target_image").ok(),
        result_image: text(row, "op_image_update_result.target_image").ok(),
    };
    runtime_activity_update_settled(status, rollback, &lease, &receipt)
}

fn agent_activity(row: &Document, status: AgentStatus) -> Result<bool, ApplyError> {
    for (envelope, field) in [
        ("workspace_id", "record.workspace_id"),
        ("worktree_id", "record.worktree_id"),
        ("creation_key", "record.creation_key"),
        ("creation_fingerprint", "record.creation_fingerprint"),
        ("last_seq", "record.conversation.last_seq"),
        ("work_next_fence", "record.work.next_fence"),
    ] {
        same(row, envelope, field)?;
    }
    for (envelope, field) in [
        ("work_lease_holder", "record.work.lease.holder"),
        ("work_lease_fence", "record.work.lease.fence"),
    ] {
        if get(row, envelope) != Some(get(row, field).unwrap_or(&Bson::Null)) {
            return Err(invalid());
        }
    }
    let queued = get(row, "record.conversation.queued_messages")
        .and_then(Bson::as_array)
        .ok_or_else(invalid)?;
    let operation = if present(row, "record.conversation.operation") {
        let state = text(row, "record.conversation.operation.state")?;
        if !matches!(
            state,
            "dispatch_fenced"
                | "write_confirmed"
                | "execution_observed"
                | "pre_write_failed"
                | "recovery_required"
                | "runtime_lost"
        ) {
            return Err(invalid());
        }
        matches!(state, "dispatch_fenced" | "recovery_required")
    } else {
        false
    };
    let cleanup = get(row, "record.work.cleanup_debt")
        .and_then(Bson::as_array)
        .ok_or_else(invalid)?;
    let deleted_invalid = status == AgentStatus::Deleted
        && (!cleanup.is_empty()
            || layer2_core::seconds_from_rfc3339(text(row, "record.deleted_at")?).is_none());
    let lease = numbered_lease(row, ActivityLeaseSubject::Agent)?;
    let revision = number(row, "revision")?;
    let active_lease = match lease {
        Some(lease) => !agent_lease_settled(row, status, &lease, revision, cleanup)?,
        None => false,
    };
    Ok(!queued.is_empty()
        || (status != AgentStatus::Deleted && present(row, "record.conversation.active_turn"))
        || operation
        || deleted_invalid
        || present(row, "record.requested_stop_reason")
        || active_lease
        || !matches!(
            status,
            AgentStatus::Ready
                | AgentStatus::Paused
                | AgentStatus::Stopped
                | AgentStatus::Failed
                | AgentStatus::Deleted
        ))
}

fn agent_lease_settled(
    row: &Document,
    status: AgentStatus,
    lease: &ActiveOpLease,
    revision: u64,
    cleanup: &[Bson],
) -> Result<bool, ApplyError> {
    if text(row, "agent_settled_operation.operation_id").ok() != Some(lease.op_id.as_str())
        || number(row, "agent_settled_operation.op_fence").ok() != Some(lease.op_fence)
        || !number(row, "agent_settled_operation.observation_generation")
            .is_ok_and(|observed| observed > 0 && observed <= revision)
    {
        return Ok(false);
    }
    if !matches!(
        lease.op_kind,
        MajorOpKind::PauseSandbox | MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
    ) {
        return Ok(true);
    }
    if status != AgentStatus::Ready
        || lease.phase != OpExecPhase::Executing
        || lease.originating_fence() != lease.op_fence
        || present(row, "record.conversation.turn_timeout")
        || !cleanup.is_empty()
        || present(row, "record.work.cleanup_not_before")
    {
        return Ok(false);
    }
    let last_skill = match get(row, "record.work.live_skills") {
        Some(Bson::Array(skills)) => skills.last(),
        None => None,
        _ => return Err(invalid()),
    };
    match last_skill {
        None => Ok(true),
        Some(Bson::Document(skill)) => match text(skill, "status")? {
            "installed" | "failed" => Ok(true),
            "pending" => Ok(false),
            _ => Err(invalid()),
        },
        _ => Err(invalid()),
    }
}

pub(super) fn command(row: &Document) -> Result<RuntimeActivityRecord, ApplyError> {
    crate::store::sandbox_mongo::require_version(row).map_err(|_| invalid())?;
    for (envelope, field) in [
        ("_id", "record.receipt.envelope.command_id"),
        ("agent_id", "record.receipt.envelope.agent_id"),
        ("agent_order", "record.receipt.agent_order"),
        ("revision", "record.revision"),
        ("status", "record.status"),
    ] {
        same(row, envelope, field)?;
    }
    let status = text(row, "status")?;
    if !matches!(
        status,
        "queued" | "in_progress" | "waiting_action" | "completed" | "failed" | "cancelled"
    ) {
        return Err(invalid());
    }
    record(
        row,
        matches!(status, "queued" | "in_progress" | "waiting_action")
            || present(row, "record.work.lease"),
    )
}
