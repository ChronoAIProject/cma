verus! {

pub open spec fn terminal_parent_step_result<R>(
    observed: CreateRollbackSnapshot<R>, step: CreateRollbackParentStep<R>,
) -> bool {
    match observed {
        CreateRollbackSnapshot::Parent(parent) => {
            &&& (step is Conflict <==> parent is None)
            &&& (parent matches Some(original) ==> step == CreateRollbackParentStep::DecodeStatus(original))
        },
        CreateRollbackSnapshot::Status { row, status } => {
            &&& (step is CheckProvisioningParent <==> status is Provisioning)
            &&& (step matches CreateRollbackParentStep::CheckProvisioningParent(original) ==> original == row)
            &&& (!(status is Provisioning) ==> step == CreateRollbackParentStep::DecodeTerminalCustody(row))
        },
        CreateRollbackSnapshot::OwnerLock { row, matched } => {
            &&& (step is Locked <==> matched == 1)
            &&& (step matches CreateRollbackParentStep::Locked(original) ==> original == row)
            &&& (matched != 1 ==> step is Conflict)
        },
    }
}

pub open spec fn terminal_parent_coordinates_match<H>(
    original: &CreateRollbackParent<'_, H>, current: &CreateRollbackParent<'_, H>,
) -> bool {
    use cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields;
    let same_origin = (original.origin, current.origin) matches (Some(left), Some(right))
        && (left.0@, left.1@) == (right.0@, right.1@);
    let origins_match = same_origin || (original.origin is None && current.origin is None);
    let same_runtime = (original.runtime, current.runtime) matches (Some(left), Some(right))
        && exact_runtime_binding_fields(left) == exact_runtime_binding_fields(right);
    let runtimes_match = same_runtime || (original.runtime is None && current.runtime is None);
    original.owner@ == current.owner@ && original.revision == current.revision
        && origins_match && runtimes_match
}

#[verifier::prophetic]
pub open spec fn terminal_parent_home_one_answer<'a, H, F: FnOnce(&'a H, &'a H) -> bool>(
    original: &CreateRollbackParent<'a, H>, current: &CreateRollbackParent<'a, H>, same_home: F,
) -> bool {
    (original.home, current.home) matches (Some(left), Some(right))
        ==> (terminal_parent_coordinates_match(original, current) ==> {
            &&& same_home.requires((left, right))
            &&& exists |answer: bool| #[trigger] same_home.ensures((left, right), answer)
            &&& forall |one: bool, other: bool|
                #[trigger] same_home.ensures((left, right), one)
                    && #[trigger] same_home.ensures((left, right), other) ==> one == other
        })
}

#[verifier::prophetic]
pub open spec fn terminal_parent_matches_result<'a, H, F: FnOnce(&'a H, &'a H) -> bool>(
    original: &CreateRollbackParent<'a, H>, current: &CreateRollbackParent<'a, H>,
    same_home: F, equal: bool,
) -> bool {
    let matching_pair = (original.home, current.home) matches (Some(left), Some(right))
        && exists |answer: bool| #[trigger] same_home.ensures((left, right), answer) && answer;
    let homes_match = (original.home is None && current.home is None) || matching_pair;
    equal == (terminal_parent_coordinates_match(original, current) && homes_match)
}

}
