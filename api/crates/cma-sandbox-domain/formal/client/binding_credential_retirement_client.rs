use cma_sandbox_domain::binding::{
    credential::credential_retirement_allowed,
    model::{BindingState, BindingWork},
};
use cma_types::SandboxId;
use vstd::prelude::*;

verus! {

pub fn check_credential_retirement_scope(
    state: &BindingState,
    work: BindingWork,
    current: &SandboxId,
    previous: Option<(&SandboxId, bool)>,
    id: &SandboxId,
) {
    let allowed = credential_retirement_allowed(state, work, current, previous, id);
    let ghost exact_prior = match previous {
        Some((old_id, retire_sandbox)) => retire_sandbox && old_id.0@ == id.0@,
        None => false,
    };
    assert(allowed && work is RetirePreviousSandbox ==> exact_prior); // checks credential_retirement_scope with binding_credential_retirement_client::check_credential_retirement_scope in binding_documents::binding_credential_retirement_checks_exact_held_target
    assert(allowed && work is RetireCurrentSandbox ==> *state is Retired && current.0@ == id.0@);
    assert(allowed ==> work is RetireCurrentSandbox || work is RetirePreviousSandbox);

    let current_id = SandboxId("sbx_current".to_owned());
    let previous_id = SandboxId("sbx_previous".to_owned());
    proof {
        reveal_strlit("sbx_current");
        reveal_strlit("sbx_previous");
    }
    let old = Some((&previous_id, true));
    let current_work = BindingWork::RetireCurrentSandbox;
    let prior_work = BindingWork::RetirePreviousSandbox;
    let exact = credential_retirement_allowed(&BindingState::Retired, current_work, &current_id, old, &current_id);
    let different = credential_retirement_allowed(&BindingState::Retired, current_work, &current_id, old, &previous_id);
    let still_live = credential_retirement_allowed(&BindingState::Provisioning, current_work, &current_id, old, &current_id);
    assert(exact && !different && !still_live);
    let prior_target = credential_retirement_allowed(&BindingState::Provisioning, prior_work, &current_id, old, &previous_id);
    let wrong_prior = credential_retirement_allowed(&BindingState::Provisioning, prior_work, &current_id, old, &current_id);
    let absent_prior = credential_retirement_allowed(&BindingState::Provisioning, prior_work, &current_id, None, &previous_id);
    assert(prior_target && !wrong_prior && !absent_prior);
    let retained = credential_retirement_allowed(&BindingState::Provisioning, prior_work, &current_id, Some((&previous_id, false)), &previous_id);
    let unrelated_work = credential_retirement_allowed(&BindingState::Retired, BindingWork::Idle, &current_id, old, &current_id);
    assert(!retained && !unrelated_work);
}

}
