verus! {

use cma_sandbox_domain::placement::placement_observation_result;
use crate::writer::{due_result, parent_result};

pub open spec fn scope_permit_result(
    scope: &WorkScope<'_>, protocol: u32, placement: ClaimPlacement<'_>,
    schedule: WorkSchedule<'_>, now: &str,
    result: Option<ScopePermit>,
) -> bool {
    result is Some <==> scope.protocol == protocol
        && placement.candidate_parent@ == placement.workspace_parent@
        && placement_observation_result(scope.placement_revision, placement.revision, placement.shard, placement.canonical_shard, scope.buckets@, true)
        && due_result(schedule, now, true)
}

pub closed spec fn permitted_parent_revision(parent: &ParentPermit) -> u64 {
    parent.revision
}

pub open spec fn parent_permit_result(
    parent: ParentSnapshot<'_>, revision: u64, result: Option<ParentPermit>,
) -> bool {
    (result is Some <==> parent_result(parent, true))
        && (result is Some ==> permitted_parent_revision(&result->Some_0) == revision)
}

pub open spec fn parent_revision_result(parent: &ParentPermit, result: u64) -> bool {
    result == permitted_parent_revision(parent)
}

pub open spec fn locked_result(matched_count: u64, result: Option<LockedParent>) -> bool {
    result is Some <==> matched_count == 1
}

pub open spec fn floor_result<E>(retained: Result<(), E>, result: Result<FloorRetained, E>) -> bool {
    match (retained, result) {
        (Ok(()), Ok(_)) => true,
        (Err(expected), Err(actual)) => expected == actual,
        _ => false,
    }
}

pub closed spec fn ordinary_workspace<T>(work: &StagedWork<T>) -> T {
    work.workspace
}

pub open spec fn stage_work_result<T>(
    workspace: Option<T>, result: Option<StagedWork<T>>,
) -> bool {
    match (workspace, result) {
        (None, None) => true,
        (Some(expected), Some(work)) => ordinary_workspace(&work) == expected,
        _ => false,
    }
}

pub closed spec fn staged_workspace<T>(claim: &StagedClaim<T>) -> T {
    claim.workspace
}

pub open spec fn stage_numbered_result<T>(
    work: StagedWork<T>, applied: bool, result: Option<StagedClaim<T>>,
) -> bool {
    (result is Some <==> applied)
        && (result is Some ==> staged_workspace(&result->Some_0) == ordinary_workspace(&work))
}

pub open spec fn finish_claim_result<T, E>(
    claim: StagedClaim<T>, commit: Commit<E>, result: Result<Option<T>, E>,
) -> bool {
    match commit {
        Commit::Committed => result == Ok(Some(staged_workspace(&claim))),
        Commit::Retry => result == Ok(None),
        Commit::Unknown(error) | Commit::Failed(error) => result == Err(error),
    }
}

pub open spec fn orphan_result<T>(evidence: T, authority_active: bool, result: Option<T>) -> bool {
    result == if authority_active { None } else { Some(evidence) }
}

}
