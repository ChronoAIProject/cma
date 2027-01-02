//! Decode or create numbered Workspace custody after the ordinary Mongo claim.

use crate::{
    claim::{workspace_probe, Probe, ProbeCustody, WorkspaceProbe},
    writer::{binding, plan_creation, ClaimRequest, CreationSnapshot, LeasePlan, ObservedCustody},
};
use cma_sandbox_domain::{lease::ActiveOpLease, status::WorkspaceStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_claim_creation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspaceCreationProbe<'a> {
    pub workspace: &'a str,
    pub status: WorkspaceStatus,
    pub resolved_commit_present: bool,
    pub recovery_present: bool,
    pub attempts: u32,
    pub staged_work_fence: u64,
    pub binding_present: bool,
    pub binding_projection: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceCreationRead<D> {
    Start(String),
    Decode {
        raw: D,
        binding_matches: Option<bool>,
    },
    Decline,
}

// Rule — A first creation uses the exact Workspace operation identity. A present raw lease is decoded only under an absent or affirmatively matching binding. No lease may start except unbound, unprepared first ordinary custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_mongo_creation_read_result(input, raw, result)))]
pub fn workspace_mongo_creation_read<D>(
    input: WorkspaceCreationProbe<'_>,
    raw: Option<D>,
) -> WorkspaceCreationRead<D> {
    let binding_matches = binding(input.binding_present, input.binding_projection);
    let probe = workspace_probe(WorkspaceProbe {
        operation_present: raw.is_some(),
        preparing: matches!(input.status, WorkspaceStatus::Preparing),
        resolved_commit_present: input.resolved_commit_present,
        prepare_recovery_present: input.recovery_present,
        attempts: input.attempts,
        custody: ProbeCustody::Mongo {
            staged_work_fence: input.staged_work_fence,
            binding_matches,
        },
    });
    match (probe, raw) {
        (Probe::Start, None) => {
            let mut operation = "workspace:".to_owned();
            operation.push_str(input.workspace);
            operation.push_str(":create");
            WorkspaceCreationRead::Start(operation)
        }
        (Probe::Decode, Some(raw)) => WorkspaceCreationRead::Decode {
            raw,
            binding_matches,
        },
        _ => WorkspaceCreationRead::Decline,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceMongoCreation<E> {
    First {
        operation_id: String,
    },
    Incumbent {
        decoded: Result<ActiveOpLease, E>,
        binding_matches: Option<bool>,
        origin_key_present: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum WorkspaceCreationFailure<E> {
    Decode(E),
    Conflict,
}

// Rule — A selected decoder error retains its exact corruption. Otherwise the existing creation custody plan selects a first lease or a transfer/reacquisition; a declined incumbent writes nothing and a successful plan carries the exact lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_mongo_creation_result(observed, request, result)))]
pub fn workspace_mongo_creation<E>(
    observed: WorkspaceMongoCreation<E>,
    request: ClaimRequest,
) -> Result<Option<ActiveOpLease>, WorkspaceCreationFailure<E>> {
    let (plan, incumbent) = match observed {
        WorkspaceMongoCreation::First { operation_id } => (
            plan_creation(CreationSnapshot::First { operation_id }, request),
            None,
        ),
        WorkspaceMongoCreation::Incumbent {
            decoded,
            binding_matches,
            origin_key_present,
        } => {
            let incumbent = match decoded {
                Ok(incumbent) => incumbent,
                Err(error) => return Err(WorkspaceCreationFailure::Decode(error)),
            };
            let plan = plan_creation(
                CreationSnapshot::Existing {
                    lease: &incumbent,
                    custody: ObservedCustody::Mongo {
                        binding_matches,
                        origin_key_present,
                    },
                },
                request,
            );
            (plan, Some(incumbent))
        }
    };
    match plan {
        LeasePlan::Replace(lease) => Ok(Some(lease)),
        LeasePlan::Resume => match incumbent {
            Some(incumbent) => Ok(Some(incumbent)),
            None => Err(WorkspaceCreationFailure::Conflict),
        },
        LeasePlan::Decline => Ok(None),
        LeasePlan::Conflict | LeasePlan::Restart(_) => Err(WorkspaceCreationFailure::Conflict),
    }
}
