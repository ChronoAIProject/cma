#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReopenPlan<R> {
    Stale,
    AgentThenSandbox(R),
    Sandbox,
}

// Rule — Stale authority refuses every write, owner restart requires its Agent fence before the parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_write_rule(validation, owner_restart, result)))]
pub fn reopen_plan<R, E>(validation: Result<(), E>, owner_restart: Option<R>) -> ReopenPlan<R> {
    if validation.is_err() {
        return ReopenPlan::Stale;
    }
    match owner_restart {
        Some(restart) => ReopenPlan::AgentThenSandbox(restart),
        None => ReopenPlan::Sandbox,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RestartValue<'a, B> {
    Text(&'a str),
    Integer(i64),
    Bson(B),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RestartFilter<'a, B> {
    pub agent: &'a str,
    pub revision: i64,
    pub lease: B,
    pub owner: &'a str,
    pub restart_operation: &'a str,
    pub fence: i64,
    pub open_operation: &'a str,
    pub open_request_sha256: &'a str,
    pub live_lease: B,
}

// Rule — Fence the captured Agent revision, owner, restart dispatch, attachment and live lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_filter_rule(input, result@)))]
pub fn restart_filter_plan<B>(
    input: RestartFilter<'_, B>,
) -> [(&'static str, RestartValue<'_, B>); 11] {
    [
        ("_id", RestartValue::Text(input.agent)),
        ("revision", RestartValue::Integer(input.revision)),
        ("op_lease", RestartValue::Bson(input.lease)),
        ("status", RestartValue::Text("restarting")),
        ("owner", RestartValue::Text(input.owner)),
        (
            "control_restart_active_v1.operation_id",
            RestartValue::Text(input.restart_operation),
        ),
        (
            "agent_restart_dispatch.operation_id",
            RestartValue::Text(input.restart_operation),
        ),
        (
            "agent_restart_dispatch.write_fence",
            RestartValue::Integer(input.fence),
        ),
        (
            "agent_restart_dispatch.attachment.operation_id",
            RestartValue::Text(input.open_operation),
        ),
        (
            "agent_restart_dispatch.attachment.request_sha256",
            RestartValue::Text(input.open_request_sha256),
        ),
        ("$expr", RestartValue::Bson(input.live_lease)),
    ]
}

// Rule — A write fences the current captured record only after exactly one match.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == reopen_match_rule(matched)))]
pub fn reopen_match(matched: u64) -> bool {
    matched == 1
}
