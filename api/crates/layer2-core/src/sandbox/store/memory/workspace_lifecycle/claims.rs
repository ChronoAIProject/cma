//! In-memory Workspace custody and runtime authority checks.

use super::*;
use cma_operation_runner::claim::{workspace_probe, Probe, ProbeCustody, WorkspaceProbe};
use cma_operation_runner::writer::{
    authority, live, next_revision, paired_write, parent_allows_claim, plan_creation, plan_removal,
    publication_parent_matches, publication_target_matches, ClaimRequest, CreationSnapshot,
    LeasePlan, ObservedCustody, ParentSnapshot, PublicationParent, PublicationTarget,
    RemovalSnapshot,
};

impl InMemorySandboxStore {
    // formal: blocked — The lock protects legacy aggregate reads and both inserts. | create_workspace_claim_orders_through_memory_store
    pub(super) fn claim_workspace(
        &self,
        id: &WorkspaceId,
        expected: Option<&Workspace>,
        holder: &str,
        now: &str,
        lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        let mut state = self.lock();
        let Some(current) = state.workspaces.get(id) else {
            return Ok(None);
        };
        let parent = state
            .sandboxes
            .get(&current.sandbox_id)
            .ok_or(SandboxStoreError::NotFound)?;
        if expected.is_some_and(|expected| expected != current)
            || !current.operation_is_due(now)
            || !parent_allows_claim(ParentSnapshot {
                owner_matches: parent.owner == current.owner,
                create_owns_workspace: false,
                archive_pending: parent.retirement_archive_pending(),
                capturing: parent.lifecycle.checkpoint_capture.is_some(),
                deferred: parent.defers_lifecycle_workspace(current),
                bootstrap_ready: current.profile_bootstrap_is_ready(parent),
                status: parent.status,
            })
        {
            return Ok(None);
        }
        let mut claimed = current.clone();
        let now_ms = workspace_timestamp_ms(now)?;
        let Some(kind) = current.operation_kind() else {
            return Ok(None);
        };
        let effect = state.workspace_effects.get(id);
        let effect = if kind == MajorOpKind::CreateWorkspace {
            let Some(effect) = claim_workspace_creation(current, effect, holder, now_ms)? else {
                return Ok(None);
            };
            effect
        } else {
            let Some(mut effect) = effect.cloned() else {
                return Ok(None);
            };
            match plan_removal(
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
            ) {
                LeasePlan::Decline => return Ok(None),
                LeasePlan::Conflict => return Err(SandboxStoreError::Conflict),
                LeasePlan::Resume => {}
                LeasePlan::Replace(lease) => effect.lease = lease,
                LeasePlan::Restart(lease) => {
                    effect.originating_fence = lease.op_fence;
                    effect.lease = lease;
                }
            }
            effect
        };
        let plan = paired_write(
            &effect.lease,
            current.work.next_fence,
            lease_expires_at,
            operation_expiry(&effect.lease)?,
        );
        claimed
            .claim_work(holder.to_string(), now, plan.ordinary_expiry)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        claimed.revision = next_revision(claimed.revision).ok_or(SandboxStoreError::Conflict)?;
        state.workspaces.insert(id.clone(), claimed.clone());
        state.workspace_effects.insert(id.clone(), effect);
        Ok(Some(claimed))
    }
}

// formal: blocked — The locked Workspace and effect carry legacy aggregate and target types. | create_workspace_claim_orders_through_memory_store
fn claim_workspace_creation(
    workspace: &Workspace,
    effect: Option<&WorkspaceEffectState>,
    holder: &str,
    now_ms: i64,
) -> Result<Option<WorkspaceEffectState>, SandboxStoreError> {
    let probe = workspace_probe(WorkspaceProbe {
        operation_present: effect.is_some(),
        preparing: workspace.status == WorkspaceStatus::Preparing,
        resolved_commit_present: workspace.resolved_commit.is_some(),
        prepare_recovery_present: workspace.work.prepare_recovery.is_some(),
        attempts: workspace.work.attempts,
        custody: ProbeCustody::Memory {
            work_lease_present: workspace.work.lease.is_some(),
            next_work_fence: workspace.work.next_fence,
        },
    });
    let snapshot = match (probe, effect) {
        (Probe::Start, None) => CreationSnapshot::First {
            operation_id: format!("workspace:{}:create", workspace.id),
        },
        (Probe::Decode, Some(effect)) => CreationSnapshot::Existing {
            lease: &effect.lease,
            custody: ObservedCustody::Memory,
        },
        _ => return Ok(None),
    };
    let plan = plan_creation(
        snapshot,
        ClaimRequest {
            holder: holder.to_owned(),
            now_ms,
        },
    );
    match plan {
        LeasePlan::Decline => Ok(None),
        LeasePlan::Conflict | LeasePlan::Restart(_) => Err(SandboxStoreError::Conflict),
        LeasePlan::Resume => Ok(effect.cloned()),
        LeasePlan::Replace(lease) => Ok(Some(match effect {
            Some(effect) => WorkspaceEffectState {
                lease,
                ..effect.clone()
            },
            None => WorkspaceEffectState::with_initial_lease(lease),
        })),
    }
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
    let effect = state
        .workspace_effects
        .get(&claimed.id)
        .ok_or(SandboxStoreError::Conflict)?;
    let current = state
        .workspaces
        .get(&claimed.id)
        .ok_or(SandboxStoreError::NotFound)?;
    let work = current
        .work
        .lease
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    if !super::super::super::workspace_content_matches(Some(current), claimed)
        || !live(
            workspace_timestamp_ms(&work.expires_at)?,
            effect.lease.lease_until_ms,
            now,
            &work.holder,
            &effect.lease.owner_member,
            Some(effect.lease.op_kind) == current.operation_kind(),
        )
    {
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
