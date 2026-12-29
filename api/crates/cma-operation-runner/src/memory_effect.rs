//! Apply a lease plan to the effect record used by the memory writer.

use cma_sandbox_domain::lease::ActiveOpLease;

use crate::claim::{workspace_probe, Probe, ProbeCustody, WorkspaceProbe};
use crate::writer::{plan_creation, ClaimRequest, CreationSnapshot, LeasePlan, ObservedCustody};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("memory_effect_spec.rs");

/// Numbered custody and the evidence that a later owner must retain.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone)]
pub struct WorkspaceEffect<Target, Agent, Worktree, DirectoryRemoval> {
    pub lease: ActiveOpLease,
    pub originating_fence: u64,
    pub discarded_initialization: Option<(String, u64)>,
    pub target: Option<Target>,
    pub agents: Vec<Agent>,
    pub worktrees: Vec<Worktree>,
    pub directory_removal: Option<DirectoryRemoval>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub struct EffectConflict;

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl<Target, Agent, Worktree, DirectoryRemoval>
    WorkspaceEffect<Target, Agent, Worktree, DirectoryRemoval>
{
    /// Rule — Install the first lease with its own fence and without prior effect evidence.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_effect_result(lease, result)))]
    pub fn with_initial_lease(lease: ActiveOpLease) -> Self {
        Self {
            originating_fence: lease.observe().fence,
            lease,
            discarded_initialization: None,
            target: None,
            agents: Vec::new(),
            worktrees: Vec::new(),
            directory_removal: None,
        }
    }

    /// Rule — A discard applies only to the current creation ID and write fence.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discard_result(self, result)))]
    pub fn initialization_discarded(&self) -> bool {
        let lease = self.lease.observe();
        matches!(
            lease.kind,
            cma_sandbox_domain::lease::MajorOpKind::CreateWorkspace
        ) && match &self.discarded_initialization {
            Some((id, fence)) => id.as_str() == lease.id && *fence == lease.fence,
            None => false,
        }
    }
}

/// Rule — Apply the selected lease and origin while retaining every existing evidence field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures apply_effect_result(prior, plan, result)))]
pub fn apply_memory_effect<Target, Agent, Worktree, DirectoryRemoval>(
    prior: Option<WorkspaceEffect<Target, Agent, Worktree, DirectoryRemoval>>,
    plan: LeasePlan,
) -> Result<Option<WorkspaceEffect<Target, Agent, Worktree, DirectoryRemoval>>, EffectConflict> {
    let effect = match plan {
        LeasePlan::Decline => return Ok(None),
        LeasePlan::Conflict => return Err(EffectConflict),
        LeasePlan::Resume => return Ok(prior),
        LeasePlan::Replace(lease) => match prior {
            Some(effect) => WorkspaceEffect { lease, ..effect },
            None => WorkspaceEffect::with_initial_lease(lease),
        },
        LeasePlan::Restart(lease) => {
            let Some(effect) = prior else {
                return Err(EffectConflict);
            };
            WorkspaceEffect {
                originating_fence: lease.observe().fence,
                lease,
                ..effect
            }
        }
    };
    Ok(Some(effect))
}

/// The ordinary work and preparation fields observed under the memory lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryPreparation {
    pub preparing: bool,
    pub resolved_commit_present: bool,
    pub prepare_recovery_present: bool,
    pub attempts: u32,
    pub work_lease_present: bool,
    pub next_work_fence: u64,
}

/// Rule — Claim the exact incumbent, or create the first numbered lease only for unclaimed initial preparation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_creation_result(
    preparation, incumbent, operation_id, request, result,
)))]
pub fn plan_memory_creation(
    preparation: MemoryPreparation,
    incumbent: Option<&ActiveOpLease>,
    operation_id: String,
    request: ClaimRequest,
) -> LeasePlan {
    let probe = workspace_probe(WorkspaceProbe {
        operation_present: incumbent.is_some(),
        preparing: preparation.preparing,
        resolved_commit_present: preparation.resolved_commit_present,
        prepare_recovery_present: preparation.prepare_recovery_present,
        attempts: preparation.attempts,
        custody: ProbeCustody::Memory {
            work_lease_present: preparation.work_lease_present,
            next_work_fence: preparation.next_work_fence,
        },
    });
    let snapshot = match (probe, incumbent) {
        (Probe::Start, None) => CreationSnapshot::First { operation_id },
        (Probe::Decode, Some(lease)) => CreationSnapshot::Existing {
            lease,
            custody: ObservedCustody::Memory,
        },
        _ => return LeasePlan::Decline,
    };
    plan_creation(snapshot, request)
}
