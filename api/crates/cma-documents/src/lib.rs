//! Agent Manager's durable documents and immutable source storage.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod rules;

#[cfg(not(verus_keep_ghost))]
pub mod document_artifacts;
#[cfg(all(feature = "storage", not(verus_keep_ghost)))]
pub mod document_storage;
#[cfg(all(feature = "storage", not(verus_keep_ghost)))]
pub mod mongo_store;

#[cfg(not(verus_keep_ghost))]
use cma_types::{
    rfc3339_at, seconds_from_rfc3339, Authorization, Caller, Capability, PublicIdentity,
    StoreError, SubjectId,
};

#[cfg(not(verus_keep_ghost))]
// formal: no decision — Read the system clock and format it with the shared clock.
fn now_rfc3339() -> String {
    rfc3339_at(std::time::SystemTime::now())
}

#[cfg(all(test, feature = "storage"))]
#[path = "../../cma-am-auth/src/dependency_test_support.rs"]
mod dependency_test_support;

#[cfg(all(test, feature = "storage"))]
#[path = "../../cma/src/store/test_visibility.rs"]
mod test_visibility;
