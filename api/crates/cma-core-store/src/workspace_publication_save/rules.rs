//! Choose the existing retry stage for ordinary Workspace publication.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SaveRetryFacts<'a> {
    pub retry_enabled: bool,
    pub renews_ordinary_work: bool,
    pub creates_workspace: bool,
    pub has_prepare_recovery: bool,
    pub current_status: &'a str,
    pub target_status: &'a str,
    pub current_is_initial: bool,
    pub target_is_initial: bool,
    pub current_execution: bool,
    pub target_execution: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(stage => ensures save_retry_stage_rule(&facts, stage)))]
pub fn save_retry_stage(facts: SaveRetryFacts<'_>) -> Option<&'static str> {
    if !facts.retry_enabled
        || !facts.renews_ordinary_work
        || !facts.creates_workspace
        || facts.has_prepare_recovery
    {
        return None;
    }
    let pin = facts.current_status == facts.target_status
        && facts.current_is_initial == facts.target_is_initial
        && !facts.current_execution
        && facts.target_execution;
    Some(if pin {
        "pre_effect_pin"
    } else {
        "workspace_save"
    })
}
