use cma_operation_runner::fenced_timeout::control_retry_custody::ControlRetryCustody;
use cma_sandbox_domain::lease::ActiveOpLease;
use cma_sandbox_ops::agent_worker::control_retry_rules::{
    control_retry_admission, ControlRetryAdmission,
};

verus! {

pub fn check_control_retry_admission_rule(current: &ActiveOpLease) {
    let candidate = ControlRetryCustody::CheckClaim(current);
    let request = control_retry_admission(&candidate, None);
    let refused = control_retry_admission(&candidate, Some(false));
    let accepted = control_retry_admission(&candidate, Some(true));
    let stale = control_retry_admission(&ControlRetryCustody::StaleFence, Some(true));
    let lost = control_retry_admission(&ControlRetryCustody::Superseded, Some(true));
    let ghost expected = request is CheckClaim && refused is Superseded
        && (accepted matches ControlRetryAdmission::Publish(lease) && lease == current)
        && stale is StaleFence && lost is Superseded;
    assert(expected); // checks control_retry_admission_rule with control_retry_client::check_control_retry_admission_rule in scoped_agent_control::control_retry_preserves_custody_and_tail_order
}

}
