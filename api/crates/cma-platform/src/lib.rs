//! Agent Manager settings, retained profiles, catalogue and operator activity.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod activity;
pub mod activity_service;
pub mod activity_storage;
pub mod auth_mode;
pub mod budget;
pub mod model_catalogue;
pub mod platform;
pub mod platform_service;
pub mod profile_authoring;
pub mod profile_policy;
pub mod profiles;
pub mod retained_availability;
pub mod runtime_switches;
pub mod secret_scanner;
pub mod settings_defaults;
pub mod settings_storage;
pub mod switch_storage;

use activity::{
    ActivityAction, ActivityId, ActivityOutcome, ActivityQuery, ActivityRecord, ActivitySummary,
    ActivityTarget,
};
use activity_service::ActivityService;
#[cfg(test)]
use activity_service::ActivityStore;
use cma_types::{
    ids, seconds_from_rfc3339, ActivityDetail, ActivityPage, ActivityRetention, AgentProfileId,
    Caller, Capability, CoreError, DetailKey, Page, SandboxProfileId, ServiceId, SkillId,
    StoreError, SubjectId, WorkspaceProfileId,
};
use platform::{
    PlatformSettings, DEFAULT_AGENT_PROFILE_ID, DEFAULT_SANDBOX_PROFILE_ID,
    DEFAULT_WORKSPACE_PROFILE_ID,
};

#[cfg(test)]
use cma_types::Authorization;
#[cfg(test)]
use platform::MAX_SANDBOX_LIMIT;

pub fn now_rfc3339() -> String {
    cma_types::rfc3339_at(std::time::SystemTime::now())
}

#[doc(hidden)]
pub mod rules;
