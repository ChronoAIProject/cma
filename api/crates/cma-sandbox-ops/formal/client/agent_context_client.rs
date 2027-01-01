use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_ops::agent_worker::support::context_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_context_parent_read_rule<S, W, T, E>(
    sandbox: Result<Option<S>, E>, workspace: Result<Option<W>, E>, worktree: Result<Option<T>, E>,
) {
    let ghost old = (sandbox, workspace, worktree);
    let outcome = combine_agent_context_parents(sandbox, workspace, worktree);
    assert(match outcome {
        Ok((s, w, t)) => old == (Ok(Some(s)), Ok(Some(w)), Ok(Some(t))),
        _ => true,
    });
    let selected = combine_agent_context_parents::<u8, u8, u8, u8>(Err(7), Err(8), Err(9));
    assert(selected == Err(AgentContextParentError::Store(7))); // checks context_parent_read_rule with agent_context_client::check_context_parent_read_rule in agent_context::parent_aggregation_keeps_original_values_and_first_refusal
    let missing = combine_agent_context_parents::<u8, u8, u8, u8>(Ok(Some(1)), Ok(None), Err(9));
    assert(missing == Err(AgentContextParentError::Missing));
}

pub fn check_context_restore_check_rule(status: SandboxStatus) {
    let needed = context_needs_restore_check(status);
    let rotating = context_needs_restore_check(SandboxStatus::Rotating);
    assert(rotating);
    let ready = context_needs_restore_check(SandboxStatus::Active);
    assert(!ready && (status == SandboxStatus::Rotating ==> needed)); // checks context_restore_check_rule with agent_context_client::check_context_restore_check_rule in agent_context::rotation_precedes_checkpoint_hold
}

pub fn check_context_parent_admission_rule(status: SandboxStatus, restored: Option<bool>, checkpoint: bool) {
    let admitted = context_parent_admission(status, restored, checkpoint);
    assert(admitted == AgentContextAdmission::Ready ==> !checkpoint);
    let both = context_parent_admission(SandboxStatus::Rotating, Some(false), true);
    assert(both == AgentContextAdmission::Updating); // checks context_parent_admission_rule with agent_context_client::check_context_parent_admission_rule in agent_context::rotation_precedes_checkpoint_hold
    let checkpoint = context_parent_admission(SandboxStatus::Rotating, Some(true), true);
    assert(checkpoint == AgentContextAdmission::Checkpoint);
    let ready = context_parent_admission(SandboxStatus::Active, None, false);
    assert(ready == AgentContextAdmission::Ready);
}

}
