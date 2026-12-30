//! Workspace custody and publication decisions delegated to the operation runner.

use crate::sandbox::WorkspaceScheduling as _;
use crate::sandbox::store::WorkspaceWorkerPolicy as _;
use super::claims::WorkspaceClaimReadback;
use super::*;
use cma_operation_runner::memory_effect::{
    apply_memory_effect, plan_memory_creation, MemoryPreparation,
};
use cma_operation_runner::memory_write::{
    plan_memory_write, publication_records, MemoryWriteError, MemoryWriteRequest,
    PublicationLookupError,
};
use cma_operation_runner::writer::{
    authority, live, memory_claim_kind, plan_removal, publication_parent_matches,
    publication_target_matches, ClaimRequest, ObservedCustody, ParentSnapshot, PublicationParent,
    PublicationTarget, RemovalSnapshot,
};

use crate::sandbox::{SandboxModelError, WorkspaceWorkLease};

impl InMemorySandboxStore {
    // formal: blocked — The transaction lock protects the snapshots supplied to plan_memory_creation, plan_removal and plan_memory_write. | create_workspace_claim_orders_through_memory_store
    pub(super) fn claim_workspace(
        &self,
        id: &WorkspaceId,
        expected: Option<&Workspace>,
        holder: &str,
        now: &str,
        lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        self.write_workspace_claim(id, |readback| {
            plan_workspace_claim(readback, expected, holder, now, lease_expires_at)
        })
    }
}

// formal: blocked — Read the effect under the claim lock and convert UTC inputs for memory_claim_kind, plan_memory_creation, plan_removal, apply_memory_effect and plan_memory_write. | create_workspace_claim_orders_through_memory_store
fn plan_workspace_claim(
    readback: WorkspaceClaimReadback<'_>,
    expected: Option<&Workspace>,
    holder: &str,
    now: &str,
    lease_expires_at: String,
) -> Result<Option<(Workspace, WorkspaceEffectState)>, SandboxStoreError> {
    let current = readback.workspace;
    let parent = readback.parent;
    let Some(kind) = memory_claim_kind(
        expected.is_none_or(|expected| expected == current),
        ParentSnapshot {
            parent_owner: parent.owner.as_str(),
            workspace_owner: current.owner.as_str(),
            create_owns_workspace: false,
            archive_pending: parent.retirement_archive_pending(),
            capturing: parent.lifecycle.checkpoint_capture.is_some(),
            deferred: parent.defers_lifecycle_workspace(current),
            bootstrap_ready: current.profile_bootstrap_is_ready(parent),
            status: parent.status,
        },
        current.work_schedule(),
        now,
    ) else {
        return Ok(None);
    };
    let now_ms = workspace_timestamp_ms(now)?;
    let effect = readback.effect();
    let effect = if kind == MajorOpKind::CreateWorkspace {
        let Some(effect) = claim_workspace_creation(current, effect, holder, now_ms)? else {
            return Ok(None);
        };
        effect
    } else {
        let Some(effect) = effect else {
            return Ok(None);
        };
        let plan = plan_removal(
            RemovalSnapshot {
                workspace_status: current.status,
                lease: &effect.lease,
                custody: ObservedCustody::Memory,
                target_present: effect.target.is_some(),
                valid_removal: current.has_valid_removal_lease(&effect.lease),
                successor_id: current.removal_successor_id(&effect.lease),
            },
            ClaimRequest {
                holder: holder.to_owned(),
                now_ms,
            },
        );
        let Some(effect) = apply_memory_effect(Some(effect.clone()), plan)
            .map_err(|_| SandboxStoreError::Conflict)?
        else {
            return Ok(None);
        };
        effect
    };
    let numbered_expiry = operation_expiry(&effect.lease)?;
    let plan = plan_memory_write(
        effect,
        MemoryWriteRequest {
            previous_revision: current.revision,
            work_fence: current.work.next_fence,
            holder: holder.to_owned(),
            now,
            requested_expiry: lease_expires_at,
            numbered_expiry,
        },
    )
    .map_err(|error| match error {
        MemoryWriteError::InvalidLease => SandboxStoreError::Corrupt(
            SandboxModelError::invalid_value("workspace.work.lease").to_string(),
        ),
        MemoryWriteError::FenceExhausted => SandboxStoreError::Corrupt(
            SandboxModelError::invalid_value("workspace.work.next_fence").to_string(),
        ),
        MemoryWriteError::RevisionExhausted => SandboxStoreError::Conflict,
    })?;
    let mut claimed = current.clone();
    claimed.revision = plan.revision;
    claimed.work.next_fence = plan.next_fence;
    claimed.work.lease = Some(WorkspaceWorkLease {
        holder: plan.holder,
        fence: plan.fence,
        expires_at: plan.expiry,
    });
    Ok(Some((claimed, plan.effect)))
}

// formal: blocked — The legacy Workspace and effect project the observed fields, with the operation ID formatted from the Workspace ID. | create_workspace_claim_orders_through_memory_store
fn claim_workspace_creation(
    workspace: &Workspace,
    effect: Option<&WorkspaceEffectState>,
    holder: &str,
    now_ms: i64,
) -> Result<Option<WorkspaceEffectState>, SandboxStoreError> {
    let plan = plan_memory_creation(
        MemoryPreparation {
            preparing: workspace.status == WorkspaceStatus::Preparing,
            resolved_commit_present: workspace.resolved_commit.is_some(),
            prepare_recovery_present: workspace.work.prepare_recovery.is_some(),
            attempts: workspace.work.attempts,
            work_lease_present: workspace.work.lease.is_some(),
            next_work_fence: workspace.work.next_fence,
        },
        effect.map(|effect| &effect.lease),
        format!("workspace:{}:create", workspace.id),
        ClaimRequest {
            holder: holder.to_owned(),
            now_ms,
        },
    );
    apply_memory_effect(effect.cloned(), plan).map_err(|_| SandboxStoreError::Conflict)
}

pub(super) fn operation_expiry(lease: &ActiveOpLease) -> Result<String, SandboxStoreError> {
    let millis = u64::try_from(lease.lease_until_ms).map_err(|_| SandboxStoreError::Conflict)?;
    let until = std::time::SystemTime::UNIX_EPOCH
        .checked_add(std::time::Duration::from_millis(millis))
        .ok_or(SandboxStoreError::Conflict)?;
    Ok(crate::rfc3339_at(until))
}

// formal: blocked — The state lock protects the effect and Workspace lookup, and the UTC parser projects ordinary expiry. | create_workspace_claim_orders_through_memory_store
pub(super) fn check_memory_claim<'a>(
    state: &'a State,
    claimed: &Workspace,
    now: i64,
) -> Result<&'a WorkspaceEffectState, SandboxStoreError> {
    let (effect, current) = publication_records(
        state.workspace_effects.get(&claimed.id),
        state.workspaces.get(&claimed.id),
    )
    .map_err(|error| match error {
        PublicationLookupError::MissingEffect => SandboxStoreError::Conflict,
        PublicationLookupError::MissingWorkspace => SandboxStoreError::NotFound,
    })?;
    let work = current
        .work
        .lease
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    let content_matches = super::super::super::workspace_content_matches(Some(current), claimed);
    // Expiry decoding is required only for the matching record.
    let expires_at = content_matches
        .then(|| workspace_timestamp_ms(&work.expires_at))
        .transpose()?;
    if !live(
        content_matches,
        current.status,
        expires_at,
        &work.holder,
        &effect.lease,
        now,
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(effect)
}

// formal: blocked — Read the effect under the same lock before comparing the supplied authority. | create_workspace_claim_orders_through_memory_store
pub(super) fn check_memory_operation<'a>(
    state: &'a State,
    claimed: &Workspace,
    lease: &ActiveOpLease,
    now: i64,
) -> Result<&'a WorkspaceEffectState, SandboxStoreError> {
    let effect = check_memory_claim(state, claimed, now)?;
    if !authority(&effect.lease, lease, effect.originating_fence) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(effect)
}

// formal: blocked — The locked Sandbox lookup and retained home representation supply the target and parent snapshots. | create_workspace_claim_orders_through_memory_store
pub(super) fn memory_target(
    state: &State,
    workspace: &Workspace,
    parent: &Sandbox,
) -> Result<WorkspaceEffectTarget, SandboxStoreError> {
    let actual = state
        .sandboxes
        .get(&workspace.sandbox_id)
        .ok_or(SandboxStoreError::NotFound)?;
    let target = WorkspaceEffectTarget::from_parent(workspace, actual)?;
    if !publication_parent_matches(parent_authority(actual), parent_authority(parent))
        || !publication_target_matches(
            Some(target_authority(&target)),
            target_authority(&WorkspaceEffectTarget::from_parent(workspace, parent)?),
        )
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(target)
}

// formal: blocked — Resolve the locked operation and target before checking the pin. | create_workspace_claim_orders_through_memory_store
pub(super) fn authorize_memory_publication<'a>(
    state: &'a State,
    workspace: &Workspace,
    parent: &Sandbox,
    lease: &ActiveOpLease,
    now: i64,
) -> Result<&'a WorkspaceEffectState, SandboxStoreError> {
    let effect = check_memory_operation(state, workspace, lease, now)?;
    let target = memory_target(state, workspace, parent)?;
    if !publication_target_matches(
        effect.target.as_ref().map(target_authority),
        target_authority(&target),
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(effect)
}

// formal: no decision — Borrow the parent fields used to fence publication.
fn parent_authority(parent: &Sandbox) -> PublicationParent<'_> {
    PublicationParent {
        revision: parent.revision,
        status: parent.status,
        key_generation: parent.credential.key_generation,
        lease: parent.operation_lease(),
    }
}

// formal: no decision — Borrow the exact runtime and home identity of the target.
fn target_authority(target: &WorkspaceEffectTarget) -> PublicationTarget<'_> {
    PublicationTarget {
        runtime: &target.runtime,
        generation: target.generation,
        boot: &target.boot,
        home: &target.home,
    }
}
