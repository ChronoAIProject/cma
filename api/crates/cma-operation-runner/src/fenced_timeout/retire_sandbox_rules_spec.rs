use cma_sandbox_domain::lease::lease_facts;

verus! {

pub open spec fn retirement_sweep_result<Sandbox, Owner, Error>(
    observed: RetirementObservation<'_, Sandbox, Owner, Error>,
    action: &RetirementAction<'_, Sandbox, Owner, Error>,
) -> bool {
    match observed {
        RetirementObservation::Discovered { sandbox, owner, lease, needs_operator_seal } => {
            let selected_target = match action {
                RetirementAction::Seal(target) | RetirementAction::Publish(target) => Some(target),
                RetirementAction::Refused(_) => None,
            };
            &&& (action is Seal) == needs_operator_seal
            &&& (action is Publish) == !needs_operator_seal
            &&& (selected_target matches Some(target)
                && target.sandbox == sandbox
                && target.owner == owner
                && target.operation_id@ == lease_facts(lease).0
                && target.write_fence == lease_facts(lease).2)
        },
        RetirementObservation::SealReturned { target, result } => {
            &&& (action matches RetirementAction::Publish(pinned) && *pinned == target)
                == (result is Ok)
            &&& (action matches RetirementAction::Refused(error)
                && result == Err(*error)) == (result is Err)
        },
    }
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
