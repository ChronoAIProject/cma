#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("connection_demand_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionDemand {
    Retain,
    Skip,
    ReadDemand,
}

/// Rule — An attached Agent remains eligible for maintenance. Otherwise skip
/// an ineligible row when required and consult demand only for idle rows.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures connection_demand_rule(attached, check_eligibility, eligible, active, demand, route)))]
pub fn connection_demand(
    attached: bool,
    check_eligibility: bool,
    eligible: bool,
    active: bool,
    demand: Option<Option<bool>>,
) -> ConnectionDemand {
    if attached {
        ConnectionDemand::Retain
    } else if check_eligibility && !eligible {
        ConnectionDemand::Skip
    } else if active {
        ConnectionDemand::Retain
    } else {
        match demand {
            Some(None) => ConnectionDemand::ReadDemand,
            Some(Some(false)) => ConnectionDemand::Skip,
            None | Some(Some(true)) => ConnectionDemand::Retain,
        }
    }
}
