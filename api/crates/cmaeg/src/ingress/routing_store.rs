//! Durable ordinary-routing admission and restart-safe scheduling custody.
//!
//! Immutable encrypted chunks precede one create-only root manifest. Only the
//! root commits admission. An interrupted chunk upload is never acknowledged as
//! accepted and needs the original request to retry; it cannot launch a turn.
//! Recovery restores the winning snapshot, not current routing configuration.
//! All records share a fixed retention boundary of at most seven days. Stored
//! event-reference expiry remains unchanged and is checked separately by any
//! dispatcher. Replica scheduling custody is injected by the ownership layer;
//! merely loading a retained plan never schedules it or authorizes effects.
mod candidate;
mod codec;
mod compatibility;
#[cfg(test)]
mod compatibility_contract_tests;
mod ingress_timing;
mod preparation_source;
mod queue;
mod recovery;
mod root;
mod store;
#[cfg(test)]
mod timing_tests;
mod types;

pub use candidate::{AdmissionTime, Candidate};
pub use queue::AdmissionQueue;
pub use recovery::{RecoveryIssue, RecoveryPage};
pub use store::PlanStore;
pub use types::{
    AdmissionError, AdmissionState, AdmittedPlan, EventIdentity, StoredTarget, MAX_SOURCE_BYTES,
};

#[cfg(test)]
mod security_tests;
#[cfg(test)]
pub(crate) mod test_server;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod message_event_tests;

#[cfg(test)]
mod queue_tests;
