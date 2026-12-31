//! NyxID wire protocol and bounded connection evidence reads for Trigger Launches.

pub mod catalog;
mod credentials;
pub mod github;
mod handoff;
pub mod handoff_rules;
pub use handoff::HandoffService;
pub mod protocol;
pub mod read_retry;
mod requestable;
mod requestable_catalog;
pub mod requestable_rules;
mod requirements;
pub mod requirements_rules;
pub mod response;
mod transport;
pub use transport::NyxidTransport;

use layer2_core::trigger_domain::ServiceConnectionError;

pub const PROVIDER_UNAVAILABLE: &str = "NyxID request failed";
const PROVIDER_MALFORMED: &str = "NyxID response was not usable";

pub fn unavailable(detail: &str) -> ServiceConnectionError {
    ServiceConnectionError::Unavailable(detail.to_owned())
}
