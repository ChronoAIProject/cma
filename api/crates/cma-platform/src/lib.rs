//! Agent Manager settings, retained profiles, catalogue and operator activity.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[cfg(not(verus_keep_ghost))]
pub mod activity;
#[cfg(not(verus_keep_ghost))]
pub mod activity_service;
#[cfg(not(verus_keep_ghost))]
pub mod activity_storage;
#[cfg(not(verus_keep_ghost))]
pub mod auth_mode;
#[cfg(not(verus_keep_ghost))]
pub mod budget;
#[cfg(not(verus_keep_ghost))]
pub mod model_catalogue;
#[cfg(not(verus_keep_ghost))]
pub mod platform;
#[cfg(not(verus_keep_ghost))]
pub mod platform_service;
#[cfg(not(verus_keep_ghost))]
pub mod profile_authoring;
#[cfg(not(verus_keep_ghost))]
pub mod profiles;
mod rules;
#[cfg(not(verus_keep_ghost))]
pub mod runtime_switches;
#[cfg(not(verus_keep_ghost))]
pub mod secret_scanner;
#[cfg(not(verus_keep_ghost))]
pub mod settings_defaults;
#[cfg(not(verus_keep_ghost))]
pub mod settings_storage;
#[cfg(not(verus_keep_ghost))]
pub mod switch_storage;

#[cfg(not(verus_keep_ghost))]
use activity::{
    ActivityAction, ActivityId, ActivityOutcome, ActivityQuery, ActivityRecord, ActivitySummary,
    ActivityTarget,
};
#[cfg(not(verus_keep_ghost))]
use activity_service::ActivityService;
#[cfg(all(test, not(verus_keep_ghost)))]
use activity_service::ActivityStore;
#[cfg(not(verus_keep_ghost))]
use cma_types::{
    ids, seconds_from_rfc3339, ActivityDetail, ActivityPage, ActivityRetention, AgentProfileId,
    Caller, Capability, CoreError, DetailKey, Page, SandboxProfileId, ServiceId, SkillId,
    StoreError, SubjectId, WorkspaceProfileId,
};
#[cfg(not(verus_keep_ghost))]
use platform::{
    PlatformSettings, DEFAULT_AGENT_PROFILE_ID, DEFAULT_SANDBOX_PROFILE_ID,
    DEFAULT_WORKSPACE_PROFILE_ID,
};

#[cfg(all(test, not(verus_keep_ghost)))]
use cma_types::Authorization;
#[cfg(all(test, not(verus_keep_ghost)))]
use platform::MAX_SANDBOX_LIMIT;

#[cfg(not(verus_keep_ghost))]
pub fn now_rfc3339() -> String {
    cma_types::rfc3339_at(std::time::SystemTime::now())
}

#[cfg(verus_keep_ghost)]
pub use rules::*;
