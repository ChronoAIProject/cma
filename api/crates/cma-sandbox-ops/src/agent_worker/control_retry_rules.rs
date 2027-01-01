use cma_operation_runner::fenced_timeout::control_retry_custody::ControlRetryCustody;
use cma_sandbox_domain::lease::ActiveOpLease;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("control_retry_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ControlRetryAdmission<'a> {
    StaleFence,
    Superseded,
    CheckClaim,
    Publish(&'a ActiveOpLease),
}

// Rule — Preserve the fenced read refusal. Only the admitted current lease and its matching cleanup claim may publish a retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_retry_admission_rule(custody, claim, result)))]
pub fn control_retry_admission<'a>(
    custody: &ControlRetryCustody<'a>,
    claim: Option<bool>,
) -> ControlRetryAdmission<'a> {
    match custody {
        ControlRetryCustody::StaleFence => ControlRetryAdmission::StaleFence,
        ControlRetryCustody::Superseded => ControlRetryAdmission::Superseded,
        ControlRetryCustody::CheckClaim(lease) => match claim {
            None => ControlRetryAdmission::CheckClaim,
            Some(false) => ControlRetryAdmission::Superseded,
            Some(true) => ControlRetryAdmission::Publish(lease),
        },
    }
}
