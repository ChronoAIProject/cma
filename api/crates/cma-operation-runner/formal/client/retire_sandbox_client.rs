use cma_operation_runner::fenced_timeout::retire_sandbox_rules::{
    retire_sandbox_plan, retirement_progress, RetireSandboxPlan,
};
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease};
use vstd::prelude::*;

verus! {

pub fn retirement_preserves_discovered_authority<Sandbox, Owner>(
    sandbox: &Sandbox, owner: &Owner, lease: &ActiveOpLease, seal: bool,
) {
    let plan = retire_sandbox_plan(sandbox, owner, lease, seal);
    let direct = retire_sandbox_plan(&17u64, &23u64, lease, false);
    let operator = retire_sandbox_plan(&17u64, &23u64, lease, true);

    assert(direct matches RetireSandboxPlan::Publish(target) && *target.sandbox == 17 && *target.owner == 23);
    assert(operator matches RetireSandboxPlan::SealThenPublish(target) && *target.sandbox == 17 && *target.owner == 23);
    assert((plan is SealThenPublish) == seal);

    let target = match &plan {
        RetireSandboxPlan::SealThenPublish(target) => target,
        RetireSandboxPlan::Publish(target) => target,
    };
    assert(target.sandbox == sandbox && target.owner == owner && target.operation_id@ == lease_facts(lease).0 && target.write_fence == lease_facts(lease).2); // checks retire_sandbox_plan_result with retire_sandbox_client::retirement_preserves_discovered_authority in fenced_timeout::retire_sandbox::retirement_seals_before_publication_with_the_discovered_writer
}

pub fn retirement_counts_only_terminal_and_preserves_first_error<E>(
    prior: Option<E>, result: Result<Option<String>, E>,
) {
    let ghost first = prior;
    let ghost returned = result;
    let progress = retirement_progress(prior, result);
    let first_refusal = retirement_progress(None, Err(7u64));
    let second_refusal = retirement_progress(Some(7u64), Err(11));
    let pending = retirement_progress::<u64>(None, Ok(None));
    let retired = retirement_progress(Some(7u64), Ok(Some("deadline".to_string())));
    assert((first is Some ==> progress.1 == first) && first_refusal == (0, Some(7)) && second_refusal == (0, Some(7))); // checks retirement_progress_result with retire_sandbox_client::retirement_counts_only_terminal_and_preserves_first_error in fenced_timeout::retire_sandbox::retirement_keeps_the_first_error_and_counts_only_terminal_rows
    assert((returned matches Ok(Some(_)) ==> progress.0 == 1) && pending == (0, None) && retired == (1, Some(7)));
    assert((returned is Err || returned matches Ok(None)) ==> progress.0 == 0);
}

}
