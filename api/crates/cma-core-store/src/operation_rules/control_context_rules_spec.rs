use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn control_target_result(
    stored: ControlIdentity<'_>, requested: ControlIdentity<'_>, revision: u64,
    next_fence: u64, result: ControlTargetCheck,
) -> bool {
    let key = stored.agent@ == requested.agent@;
    let owner = stored.owner@ == requested.owner@;
    let counters = revision > 0 && next_fence > 0;
    let parents = stored.worktree@ == requested.worktree@
        && stored.workspace@ == requested.workspace@ && stored.sandbox@ == requested.sandbox@;
    match result {
        ControlTargetCheck::WrongKey => !key,
        ControlTargetCheck::NotFound => key && !owner,
        ControlTargetCheck::InvalidCounter => key && owner && !counters,
        ControlTargetCheck::Conflict => key && owner && counters && !parents,
        ControlTargetCheck::Exact => key && owner && counters && parents,
    }
}

pub open spec fn control_parent_links_result(
    agent: ControlIdentity<'_>, parents: ControlParents<'_>, result: bool,
) -> bool {
    result <==> {
        &&& parents.worktree@ == agent.worktree@
        &&& parents.worktree_agent matches Some(id) && id@ == agent.agent@
        &&& parents.worktree_owner@ == agent.owner@
        &&& parents.worktree_workspace@ == agent.workspace@
        &&& parents.worktree_sandbox@ == agent.sandbox@
        &&& parents.workspace@ == agent.workspace@
        &&& parents.workspace_owner@ == agent.owner@
        &&& parents.workspace_sandbox@ == agent.sandbox@
        &&& parents.sandbox@ == agent.sandbox@
        &&& parents.sandbox_owner@ == agent.owner@
    }
}

pub open spec fn control_worker_parent_reads_result<S, W, T, E>(
    sandbox: Result<Option<S>, E>, workspace: Result<Option<W>, E>,
    worktree: Result<Option<T>, E>, result: Result<(S, W, T), WorkerParentFailure<E>>,
) -> bool {
    match (sandbox, workspace, worktree) {
        (Err(error), _, _) | (Ok(Some(_)), Err(error), _)
            | (Ok(Some(_)), Ok(Some(_)), Err(error)) => result == Err(WorkerParentFailure::Read(error)),
        (Ok(None), _, _) | (Ok(Some(_)), Ok(None), _)
            | (Ok(Some(_)), Ok(Some(_)), Ok(None)) => result == Err(WorkerParentFailure::Missing),
        (Ok(Some(sandbox)), Ok(Some(workspace)), Ok(Some(worktree))) => result == Ok((sandbox, workspace, worktree)),
    }
}

pub open spec fn control_branch_hex(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
}

pub open spec fn control_worker_checkout_result(checkout: ControlCheckout<'_>, result: bool) -> bool {
    let branch = checkout.branch.spec_bytes();
    let prefix = checkout.legacy_branch.spec_bytes();
    result <==> {
        &&& checkout.path@ == checkout.canonical_path@
        &&& prefix.is_prefix_of(branch)
        &&& (branch.len() == prefix.len() || {
            &&& branch.len() == prefix.len() + 65
            &&& branch[prefix.len() as int] == b'-'
            &&& forall |i: int| prefix.len() < i < branch.len() ==> control_branch_hex(#[trigger] branch[i])
        })
        &&& ((checkout.resolved_commit matches Some(commit) && commit@ == checkout.base_commit@)
            || (checkout.base_commit@.len() == 0 && checkout.no_runtime_effects
                && (checkout.agent_origin matches Some(agent) && checkout.sandbox_origin matches Some(sandbox)
                    && agent@ == sandbox@)))
    }
}

pub open spec fn control_worker_context_hold_result(
    status: SandboxStatus, restored: Option<bool>, checkpoint: bool, result: WorkerContextHold,
) -> bool {
    let passes_rotation = !(status is Rotating) || (restored matches Some(value) && value);
    match result {
        WorkerContextHold::CheckRestoredConnection => status is Rotating && restored is None,
        WorkerContextHold::RuntimeUpdate => status is Rotating && (restored matches Some(value) && !value),
        WorkerContextHold::Checkpoint => passes_rotation && checkpoint,
        WorkerContextHold::Ready => passes_rotation && !checkpoint,
    }
}

}
