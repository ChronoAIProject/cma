//! NyxID wire protocol and bounded connection evidence reads for Trigger Launches.

pub mod protocol;
pub mod read_retry;
pub mod response;

use layer2_core::trigger_domain::ServiceConnectionError;

pub const PROVIDER_UNAVAILABLE: &str = "NyxID request failed";
const PROVIDER_MALFORMED: &str = "NyxID response was not usable";

pub fn unavailable(detail: &str) -> ServiceConnectionError {
    ServiceConnectionError::Unavailable(detail.to_owned())
}
