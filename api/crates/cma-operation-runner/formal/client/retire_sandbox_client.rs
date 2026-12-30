use cma_operation_runner::fenced_timeout::retire_sandbox_rules::{
    retire_sandbox_plan, RetireSandboxPlan,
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

}
