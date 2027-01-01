//! Schedule operator-approved report warming and plan its live canary check.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_warmer_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WarmSchedule {
    pub interval_seconds: u64,
    pub deadline_seconds: u64,
    pub lease_seconds: u64,
    pub key: &'static str,
    pub schema_version: i64,
    pub initial_expiry: i64,
    pub initial_holder: &'static str,
    pub holder_prefix: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(schedule => ensures warm_schedule_rule(enabled, warm_enabled, every, schedule)))]
pub fn warm_schedule(enabled: bool, warm_enabled: bool, every: u64) -> Option<WarmSchedule> {
    if !enabled || !warm_enabled {
        return None;
    }
    Some(WarmSchedule {
        interval_seconds: every,
        deadline_seconds: 45,
        lease_seconds: 70,
        key: "view-warmer",
        schema_version: 1,
        initial_expiry: 0,
        initial_holder: "",
        holder_prefix: "usage-warmer-",
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WarmCanary<'a> {
    pub principal: &'a str,
    pub sandbox_id: &'a str,
    pub admin: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WarmScopePlan<'a> {
    pub principal: &'a str,
    pub admin: bool,
    pub requested_id: Option<&'a str>,
    pub canary: Option<WarmCanary<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures warm_scope_plan_rule(principal, admin, sandbox_id, &plan)))]
pub fn warm_scope_plan<'a>(
    principal: &'a str,
    admin: bool,
    sandbox_id: Option<&'a str>,
) -> WarmScopePlan<'a> {
    let canary = match sandbox_id {
        Some(sandbox_id) => Some(WarmCanary {
            principal,
            sandbox_id,
            admin: false,
        }),
        None => None,
    };
    WarmScopePlan {
        principal,
        admin,
        requested_id: sandbox_id,
        canary,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(success => ensures warm_success_rule(observed, success)))]
pub fn warm_success<E, F>(observed: Result<Result<(), E>, F>) -> bool {
    matches!(observed, Ok(Ok(())))
}
