#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inspection_park_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InspectionOwner<'a> {
    pub agent: &'a str,
    pub member: &'a str,
    pub epoch: u64,
    pub protocol: u32,
}

// Rule — CLAUDE.md §5, The database is the only authority. A receiver refusal can park only the exact observed Agent authority on the same retained runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_refusal_rule(refused, admitted, observed_runtime, bound_runtime, result)))]
pub fn matches_inspection_refusal(
    refused: InspectionOwner<'_>,
    admitted: InspectionOwner<'_>,
    observed_runtime: &str,
    bound_runtime: Option<&str>,
) -> bool {
    refused.agent == admitted.agent
        && refused.member == admitted.member
        && refused.epoch == admitted.epoch
        && refused.protocol == admitted.protocol
        && bound_runtime == Some(observed_runtime)
}

// Rule — CLAUDE.md §5, The database is the only authority. Deadline and transport refusals during a numbered Start use its existing operation timeout without installing an inspection park.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_start_exception_rule(starting, transient, result)))]
pub fn permits_start_inspection_park(starting: bool, transient: bool) -> bool {
    !starting || !transient
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InspectionRefusalClass {
    Deadline,
    TransportUnavailable,
    Other,
}

// Rule — Only the exact owner and prior runtime may park. StartAgent's existing timeout handles deadline and transport refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_start_route_rule(returned, admitted, runtime, expected, kind, failure, result)))]
pub fn inspection_start_route(
    returned: InspectionOwner<'_>,
    admitted: InspectionOwner<'_>,
    runtime: &str,
    expected: Option<&str>,
    kind: cma_sandbox_domain::lease::MajorOpKind,
    failure: InspectionRefusalClass,
) -> bool {
    matches_inspection_refusal(returned, admitted, runtime, expected)
        && permits_start_inspection_park(
            matches!(kind, cma_sandbox_domain::lease::MajorOpKind::StartAgent),
            matches!(
                failure,
                InspectionRefusalClass::Deadline | InspectionRefusalClass::TransportUnavailable
            ),
        )
}
