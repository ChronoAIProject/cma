//! In-memory Workspace custody and runtime authority checks.

use super::*;
use cma_operation_runner::fenced_timeout::create_workspace_memory_custody::{
    memory_claim_lookup, memory_workspace_authority, memory_workspace_expiry_read,
    memory_workspace_live, memory_workspace_parent_target, memory_workspace_pin,
    memory_workspace_target, MemoryClaimLookup, MemoryClaimNext, MemoryWorkspaceContent,
    MemoryWorkspaceCustodyError, MemoryWorkspaceExpiry,
};
use cma_operation_runner::fenced_timeout::create_workspace_memory_creation::memory_workspace_creation;
use cma_operation_runner::memory_effect::{apply_memory_effect, MemoryPreparation};
use cma_operation_runner::memory_write::{
    plan_memory_write, publication_records, MemoryWriteError, MemoryWriteRequest,
    PublicationLookupError,
};
use cma_operation_runner::writer::{
    memory_claim_kind, plan_removal, ClaimRequest, ObservedCustody, ParentSnapshot, PublicationParent,
    PublicationTarget, RemovalSnapshot,
};

use crate::sandbox::{SandboxModelError, WorkspaceWorkLease};

impl InMemorySandboxStore {
    // formal: blocked — Read and write both Workspace custody rows under the memory Store lock. | Locked Workspace and Sandbox aggregates, UTC codec and stored lease representation | Absent child precedes absent parent, then memory_workspace_expectation, memory_claim_kind and memory_workspace_claim_route select the paired ordinary and numbered claims. | sandbox::store::memory::workspace_lifecycle::claim_contract_tests::create_workspace_claim_orders_through_memory_store, sandbox::store::memory::workspace_lifecycle::claim_contract_tests::create_workspace_memory_missing_child_precedes_missing_parent, sandbox::store::memory::workspace_lifecycle::claim_contract_tests::create_workspace_memory_declines_before_lease_conflict_and_commits_neither_lease
    pub(super) fn claim_workspace(
        &self,
        id: &WorkspaceId,
        expected: Option<&Workspace>,
        holder: &str,
        now: &str,
        lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        use cma_operation_runner::fenced_timeout::create_workspace_memory_lifecycle::{
            memory_workspace_claim_route, memory_workspace_expectation, MemoryClaimRoute,
        };
        let mut state = self.lock();
        let opening = memory_claim_lookup::<_, &Sandbox>(
            MemoryClaimLookup::Workspace(state.workspaces.get(id)),
        );
        let MemoryClaimNext::ReadParent(current) = opening else {
            return Ok(None);
        };
        let parent = memory_claim_lookup(MemoryClaimLookup::Parent {
            workspace: current,
            parent: state.sandboxes.get(&current.sandbox_id),
        });
        let MemoryClaimNext::CheckEligibility { workspace: current, parent } = parent else {
            return Err(SandboxStoreError::NotFound);
        };
        let Some(kind) = memory_claim_kind(
            memory_workspace_expectation(expected, current, |expected, current| {
                expected == current
            }),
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
        let effect = state.workspace_effects.get(id);
        let effect = match memory_workspace_claim_route(Some(kind), effect) {
            MemoryClaimRoute::Create(effect) => {
                let Some(effect) = claim_workspace_creation(current, effect, holder, now_ms)?
                else {
                    return Ok(None);
                };
                effect
            }
            MemoryClaimRoute::Remove(effect) => {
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
            }
            MemoryClaimRoute::Decline => return Ok(None),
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
        state.workspaces.insert(id.clone(), claimed.clone());
        state.workspace_effects.insert(id.clone(), plan.effect);
        Ok(Some(claimed))
    }
}

// formal: blocked — Project the retained Workspace and effect into the creation claim decision. | Legacy Workspace and locked effect representation | The exact Workspace-derived first operation key and incumbent lease plan retain all existing evidence through reacquisition. | sandbox::store::memory::workspace_lifecycle::claim_contract_tests::create_workspace_live_memory_claim_resumes_only_the_same_member
fn claim_workspace_creation(
    workspace: &Workspace,
    effect: Option<&WorkspaceEffectState>,
    holder: &str,
    now_ms: i64,
) -> Result<Option<WorkspaceEffectState>, SandboxStoreError> {
    let plan = memory_workspace_creation(
        workspace.id.as_str(),
        MemoryPreparation {
            preparing: workspace.status == WorkspaceStatus::Preparing,
            resolved_commit_present: workspace.resolved_commit.is_some(),
            prepare_recovery_present: workspace.work.prepare_recovery.is_some(),
            attempts: workspace.work.attempts,
            work_lease_present: workspace.work.lease.is_some(),
            next_work_fence: workspace.work.next_fence,
        },
        effect.map(|effect| &effect.lease),
        ClaimRequest {
            holder: holder.to_owned(),
            now_ms,
        },
    );
    apply_memory_effect(effect.cloned(), plan).map_err(|_| SandboxStoreError::Conflict)
}

pub(super) fn operation_expiry(lease: &ActiveOpLease) -> Result<String, SandboxStoreError> {
    let millis = cma_operation_runner::fenced_timeout::create_workspace_memory_lifecycle::memory_numbered_expiry(lease.lease_until_ms)
        .ok_or(SandboxStoreError::Conflict)?;
    let until = std::time::SystemTime::UNIX_EPOCH
        .checked_add(std::time::Duration::from_millis(millis))
        .ok_or(SandboxStoreError::Conflict)?;
    Ok(crate::rfc3339_at(until))
}

// formal: blocked — Resolve ordinary claim custody under the memory Store lock. | Locked aggregate equality and UTC parser | Effect and Workspace must exist, followed by matching work content before interpreting the ordinary expiry. | sandbox::store::memory::workspace_lifecycle::claim_contract_tests::check_memory_claim_requires_the_stored_effect_workspace_and_content, sandbox::store::memory::workspace_lifecycle::claim_contract_tests::create_workspace_claim_orders_through_memory_store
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
    let content = match current.work.lease.as_ref() {
        Some(work) => MemoryWorkspaceContent::Compare {
            current,
            claimed,
            expiry: MemoryWorkspaceExpiry { stamp: &work.expires_at, holder: &work.holder },
        },
        None => MemoryWorkspaceContent::MissingWork,
    };
    let expiry = memory_workspace_expiry_read(content, |current, claimed| {
        super::super::super::workspace_content_matches(Some(current), claimed)
    })
    .ok_or(SandboxStoreError::Conflict)?;
    memory_workspace_live(
        workspace_timestamp_ms(expiry.stamp),
        current.status,
        expiry.holder,
        &effect.lease,
        now,
    )
    .map_err(memory_custody_error)?;
    Ok(effect)
}

// formal: blocked — Apply the Runner authority check to the admitted ordinary claim. | Locked Workspace effect and aggregate check | Only the exact numbered operation and its originating fence can advance after the ordinary claim succeeds. | sandbox::store::memory::workspace_lifecycle::claim_contract_tests::check_memory_operation_requires_the_exact_numbered_lease, sandbox::store::memory::workspace_lifecycle::claim_contract_tests::create_workspace_claim_orders_through_memory_store
pub(super) fn check_memory_operation<'a>(
    state: &'a State,
    claimed: &Workspace,
    lease: &ActiveOpLease,
    now: i64,
) -> Result<&'a WorkspaceEffectState, SandboxStoreError> {
    let effect = check_memory_claim(state, claimed, now)?;
    memory_workspace_authority(effect, &effect.lease, lease, effect.originating_fence)
        .ok_or(SandboxStoreError::Conflict)
}

// formal: blocked — Build the retained and supplied target against the locked Sandbox snapshot. | Locked Sandbox and legacy attached Home identity | The actual target error wins before parent drift, and only matching parent authority allows the supplied target check. | sandbox::store::memory::workspace_lifecycle::claim_contract_tests::create_workspace_memory_publication_preserves_target_refusal_order
pub(super) fn memory_target(
    state: &State,
    workspace: &Workspace,
    parent: &Sandbox,
) -> Result<WorkspaceEffectTarget, SandboxStoreError> {
    let actual = state
        .sandboxes
        .get(&workspace.sandbox_id)
        .ok_or(SandboxStoreError::NotFound)?;
    let target = memory_workspace_parent_target(
        WorkspaceEffectTarget::from_parent(workspace, actual),
        parent_authority(actual),
        parent_authority(parent),
    )
    .map_err(memory_custody_error)?;
    let supplied = WorkspaceEffectTarget::from_parent(workspace, parent);
    let supplied = match &supplied {
        Ok(target) => Ok(target_authority(target)),
        Err(error) => Err(error.clone()),
    };
    memory_workspace_target(target_authority(&target), supplied)
        .map_err(memory_custody_error)?;
    Ok(target)
}

// formal: blocked — Resolve publication custody and the exact Runtime target under the memory Store lock. | Locked Workspace effect, Sandbox and attached Home | Operation custody and target agreement must both hold before comparison to the retained target pin. | sandbox::store::memory::workspace_lifecycle::claim_contract_tests::authorize_memory_publication_requires_the_pinned_target_and_parent, sandbox::store::memory::workspace_lifecycle::claim_contract_tests::create_workspace_claim_orders_through_memory_store
pub(super) fn authorize_memory_publication<'a>(
    state: &'a State,
    workspace: &Workspace,
    parent: &Sandbox,
    lease: &ActiveOpLease,
    now: i64,
) -> Result<&'a WorkspaceEffectState, SandboxStoreError> {
    let effect = check_memory_operation(state, workspace, lease, now)?;
    let target = memory_target(state, workspace, parent)?;
    memory_workspace_pin(
        effect,
        effect.target.as_ref().map(target_authority),
        target_authority(&target),
    )
    .ok_or(SandboxStoreError::Conflict)
}

// formal: no decision — Map the selected refusal and carry the original observation error.
fn memory_custody_error(error: MemoryWorkspaceCustodyError<SandboxStoreError>) -> SandboxStoreError {
    match error {
        MemoryWorkspaceCustodyError::Conflict => SandboxStoreError::Conflict,
        MemoryWorkspaceCustodyError::Observation(error) => error,
    }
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
pub(super) fn target_authority(target: &WorkspaceEffectTarget) -> PublicationTarget<'_> {
    PublicationTarget {
        runtime: &target.runtime,
        generation: target.generation,
        boot: &target.boot,
        home: &target.home,
    }
}
