verus! {

use cma_sandbox_domain::status::{workspace_edge, workspace_label, transition_refusal};

pub open spec fn workspace_transition_frame_result<F,T>(current: WorkspaceStatus, next: WorkspaceStatus, revision: u64, resolved_commit_present: bool, failure: Option<F>, at: T, ready_at: Option<T>, removed_at: Option<T>, result: Result<WorkspaceTransitionFrame<F,T>,SandboxModelError>) -> bool {
    let shape = (next is Failed) == (failure is Some);
    let edge = workspace_edge(current,next);
    let commit = !(next is Ready) || resolved_commit_present;
    let revision_valid = revision < u64::MAX;
    &&& (result == Err(SandboxModelError::InvalidValue { field: "workspace.failed" }) <==> !shape)
    &&& (result matches Err(error) && transition_refusal(error,"workspace",workspace_label(current),workspace_label(next)) <==> shape && !edge)
    &&& (result == Err(SandboxModelError::InvalidValue { field: "workspace.resolved_commit" }) <==> shape && edge && !commit)
    &&& (result == Err(SandboxModelError::InvalidValue { field: "workspace.revision" }) <==> shape && edge && commit && !revision_valid)
    &&& (result is Ok <==> shape && edge && commit && revision_valid)
    &&& (result matches Ok(frame) ==> frame.status == next && frame.failure == failure
        && frame.revision as int == revision as int + 1
        && frame.ready_at == if next is Ready { Some(at) } else { ready_at }
        && frame.removed_at == if next is Removed { Some(at) } else { removed_at })
}

pub open spec fn workspace_recovery_settlement_result<F,S>(attempt: Option<&str>, operation: &str, failure: Option<F>, source: WorkspaceRecoverySource<S>, result: Option<WorkspaceRecoverySettlement<F,S>>) -> bool {
    let matches = attempt matches Some(id) && id@ == operation@;
    &&& (result is Some <==> matches)
    &&& (result matches Some(plan) ==> plan.failure == failure
        && (plan.source_commit is Replace <==> failure is None && source is Snapshot)
        && (plan.source_commit matches WorkspaceRecoverySourceWrite::Replace(commit) ==> source == WorkspaceRecoverySource::Snapshot(commit))
        && (plan.source_commit is Keep <==> failure is Some || source is Other))
}

pub open spec fn workspace_recovery_name_result<E>(observed: Result<String,E>, expected: &str, mismatch: E, result: Result<(),E>) -> bool {
    match observed {
        Ok(name) if name@ == expected@ => result == Ok(()),
        Ok(_) => result == Err(mismatch),
        Err(error) => result == Err(error),
    }
}

}
