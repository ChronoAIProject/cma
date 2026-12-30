use cma_sandbox_domain::lease::lease_facts;

verus! {

pub open spec fn retire_sandbox_plan_result<Sandbox, Owner>(
    sandbox: &Sandbox,
    owner: &Owner,
    lease: &ActiveOpLease,
    needs_operator_seal: bool,
    plan: &RetireSandboxPlan<'_, Sandbox, Owner>,
) -> bool {
    let target = match plan {
        RetireSandboxPlan::SealThenPublish(target) => target,
        RetireSandboxPlan::Publish(target) => target,
    };
    &&& (plan is SealThenPublish) == needs_operator_seal
    &&& target.sandbox == sandbox
    &&& target.owner == owner
    &&& target.operation_id@ == lease_facts(lease).0
    &&& target.write_fence == lease_facts(lease).2
}

pub open spec fn retirement_progress_result<E>(
    first_error: Option<E>,
    publication: Result<Option<String>, E>,
    progress: (usize, Option<E>),
) -> bool {
    &&& progress.0 <= 1
    &&& (progress.0 == 1) == (publication matches Ok(Some(_)))
    &&& (first_error is Some ==> progress.1 == first_error)
    &&& (first_error is None ==> match publication {
        Ok(_) => progress.1 is None,
        Err(error) => progress.1 == Some(error),
    })
}

}
