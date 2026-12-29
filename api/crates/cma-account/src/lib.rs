//! Account deletion state, persistence contracts and erasure policy.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod deletion;
pub mod erasure;
pub mod identity_activity;
pub mod profile_sources;
pub mod receipts;
pub mod sandbox_claims;
pub mod store_policy;
pub mod worker_policy;

use cma_types::{rfc3339_at, seconds_from_rfc3339, SubjectId};

// formal: blocked — SystemTime::now supplies the observation to cma_types::rfc3339_at. The shared formatter delegates calendar selection to its proved UTC rule. | worker_steps_persist_the_observed_whole_second
fn now_rfc3339() -> String {
    rfc3339_at(std::time::SystemTime::now())
}
