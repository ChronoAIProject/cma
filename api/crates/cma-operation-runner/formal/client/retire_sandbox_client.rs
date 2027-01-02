use cma_operation_runner::fenced_timeout::retire_sandbox_rules::{
    retirement_action, retirement_progress, RetireSandboxTarget, RetirementAction,
    RetirementObservation,
};
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease};
use vstd::prelude::*;

verus! {

pub fn retirement_preserves_discovered_authority<Sandbox, Owner>(
    sandbox: &Sandbox, owner: &Owner, lease: &ActiveOpLease, seal: bool,
) {
    let action = retirement_action::<Sandbox, Owner, u64>(RetirementObservation::Discovered {
        sandbox, owner, lease, needs_operator_seal: seal,
    });
    let direct = retirement_action::<u64, u64, u64>(RetirementObservation::Discovered {
        sandbox: &17u64, owner: &23u64, lease, needs_operator_seal: false,
    });
    let legacy = retirement_action::<u64, u64, u64>(RetirementObservation::Discovered {
        sandbox: &17u64, owner: &23u64, lease, needs_operator_seal: true,
    });
    assert(direct matches RetirementAction::Publish(target)
        && *target.sandbox == 17 && *target.owner == 23);
    assert(legacy matches RetirementAction::Seal(target)
        && *target.sandbox == 17 && *target.owner == 23);
    assert((action is Seal) == seal && (action is Publish) == !seal);
    match &action {
        RetirementAction::Seal(target) | RetirementAction::Publish(target) => {
            assert(target.sandbox == sandbox && target.owner == owner);
            assert(target.operation_id@ == lease_facts(lease).0
                && target.write_fence == lease_facts(lease).2);
        },
        RetirementAction::Refused(_) => assert(!(action is Refused)),
    }
    let target = RetireSandboxTarget { sandbox: &17u64, owner: &23u64,
        operation_id: "original-retirement", write_fence: 9 };
    let ghost original = target;
    let accepted = retirement_action::<u64, u64, u64>(RetirementObservation::SealReturned {
        target, result: Ok(()),
    });
    let refused = retirement_action(RetirementObservation::SealReturned {
        target: RetireSandboxTarget { sandbox: &17u64, owner: &23u64,
            operation_id: "original-retirement", write_fence: 9 },
        result: Err(41u64),
    });
    assert(refused matches RetirementAction::Refused(error) && error == 41); // checks retirement_sweep_result with retire_sandbox_client::retirement_preserves_discovered_authority in fenced_timeout::retire_sandbox::retirement_seals_before_publication_with_the_discovered_writer
    assert(accepted matches RetirementAction::Publish(pinned) && pinned == original);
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
