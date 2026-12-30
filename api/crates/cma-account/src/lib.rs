//! Account deletion state, persistence contracts and erasure policy.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[doc(hidden)]
pub mod audit_policy;
pub mod deletion;
pub mod erasure;
#[doc(hidden)]
pub mod event_policy;
pub mod identity_activity;
pub mod profile_sources;
pub mod receipts;
pub mod reference_policy;
pub mod retirement_policy;
pub mod sandbox_claims;
pub mod store_policy;
pub mod worker_policy;
#[doc(hidden)]
pub mod work_policy;

use cma_types::{rfc3339_at, seconds_from_rfc3339, SubjectId};

// formal: blocked — SystemTime::now supplies the observation to cma_types::rfc3339_at. The shared formatter delegates calendar selection to its proved UTC rule. | worker_steps_persist_the_observed_whole_second
fn now_rfc3339() -> String {
    rfc3339_at(std::time::SystemTime::now())
}
