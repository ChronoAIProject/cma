//! Select effects from retained Bot work and credential state.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bot_workflow_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BotJob {
    Create,
    Cleanup,
    Delete,
    Disable,
    Enable,
    Rotate,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum JobEffect {
    Create,
    Cleanup,
    Configure { enabled: bool },
    Rotate,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bot_job_effect_rule(job, &result)))]
pub fn bot_job_effect(job: Option<BotJob>) -> Option<JobEffect> {
    match job? {
        BotJob::Create => Some(JobEffect::Create),
        BotJob::Cleanup | BotJob::Delete => Some(JobEffect::Cleanup),
        BotJob::Disable => Some(JobEffect::Configure { enabled: false }),
        BotJob::Enable => Some(JobEffect::Configure { enabled: true }),
        BotJob::Rotate => Some(JobEffect::Rotate),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CredentialSlot {
    Current,
    Replacement,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bot_credential_slot_rule(rotate, result)))]
pub fn bot_credential_slot(rotate: bool) -> CredentialSlot {
    if rotate {
        CredentialSlot::Replacement
    } else {
        CredentialSlot::Current
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bot_rotation_fresh_rule(step, result)))]
pub fn bot_rotation_fresh(step: Option<&str>) -> bool {
    matches!(step, Some(value) if value == "admitted")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bot_cleanup_deleted_rule(job, result)))]
pub fn bot_cleanup_deleted(job: Option<BotJob>) -> bool {
    matches!(job, Some(BotJob::Delete))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BotDeliveryState {
    Disabled,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bot_disabled_route_lookup_rule(state, connection, result)))]
pub fn bot_disabled_route_lookup(
    state: BotDeliveryState,
    connection: Option<&str>,
) -> Option<&'static str> {
    if matches!(state, BotDeliveryState::Disabled) && connection.is_none() {
        Some("read_retained_route_key")
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BotKeyPurpose {
    Agent,
    Route,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bot_cleanup_route_key_rule(role, key, result)))]
pub fn bot_cleanup_route_key(role: BotKeyPurpose, key: &str) -> Option<&str> {
    if matches!(role, BotKeyPurpose::Route) {
        Some(key)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bot_cleanup_confirmed_rule(channel_present, key_count, result)))]
pub fn bot_cleanup_confirmed(channel_present: bool, key_count: Option<usize>) -> bool {
    !channel_present && matches!(key_count, Some(0))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BotRunStart {
    RunPending,
    InspectExpiry,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bot_run_start_rule(pending, result)))]
pub fn bot_run_start(pending: bool) -> BotRunStart {
    if pending {
        BotRunStart::RunPending
    } else {
        BotRunStart::InspectExpiry
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bot_requires_relay_rule(connection, result)))]
pub fn bot_requires_relay(connection: Option<&str>) -> bool {
    connection.is_none()
}
