use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn lineage_text_rule(stored: Option<&str>, text: &str, result: bool) -> bool {
    result <==> stored is Some && stored->0@ == text@
}

pub open spec fn target_refusal_rule(
    agent: &ControlSubject<'_>, counters: (u64, u64), target: &ControlSubject<'_>, result: Option<TargetRefusal>,
) -> bool {
    let lineage = agent.worktree@ == target.worktree@ && agent.workspace@ == target.workspace@ && agent.sandbox@ == target.sandbox@;
    match result {
        Some(TargetRefusal::Identity) => agent.agent@ != target.agent@,
        Some(TargetRefusal::Owner) => agent.agent@ == target.agent@ && agent.owner@ != target.owner@,
        Some(TargetRefusal::Counters) => agent.agent@ == target.agent@ && agent.owner@ == target.owner@
            && (counters.0 == 0 || counters.1 == 0),
        Some(TargetRefusal::Lineage) => agent.agent@ == target.agent@ && agent.owner@ == target.owner@
            && counters.0 > 0 && counters.1 > 0 && !lineage,
        None => agent.agent@ == target.agent@ && agent.owner@ == target.owner@ && counters.0 > 0 && counters.1 > 0 && lineage,
    }
}

pub open spec fn parent_lineage_rule(agent: &ControlSubject<'_>, parents: &ParentRows<'_>, result: bool) -> bool {
    let tree = parents.worktree;
    result <==> {
        &&& (tree.id@, tree.workspace@, tree.sandbox@, tree.owner@) == (agent.worktree@, agent.workspace@, agent.sandbox@, agent.owner@)
        &&& lineage_text_rule(tree.agent, agent.agent, true)
        &&& (parents.workspace.0@, parents.workspace.1@, parents.workspace.2@) == (agent.workspace@, agent.sandbox@, agent.owner@)
        &&& (parents.sandbox.0@, parents.sandbox.1@) == (agent.sandbox@, agent.owner@)
    }
}

pub open spec fn receipt_names(target: &ControlSubject, agent: &ControlSubject, scheduled: i64, revision: u64) -> bool {
    &&& target.agent@ == agent.agent@
    &&& target.worktree@ == agent.worktree@
    &&& target.workspace@ == agent.workspace@
    &&& target.sandbox@ == agent.sandbox@
    &&& target.owner@ == agent.owner@
    &&& 0 <= scheduled <= revision
}

pub open spec fn receipt_subject_rule(
    target: &ControlSubject, agent: &ControlSubject, scheduled: i64, revision: u64, result: bool,
) -> bool {
    result <==> receipt_names(target, agent, scheduled, revision)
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
