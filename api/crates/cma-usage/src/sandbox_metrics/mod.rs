//! Observational resource reports. These quantities never authorize billing.
pub mod aggregate;
pub(crate) mod aggregate_rules;
pub mod allocation;
pub mod cursor;
pub mod initial;
pub mod measured_evidence;
pub mod model;
pub mod options;
pub mod owner_allocation;
pub mod query;
pub mod receipt;
pub mod series;
pub mod service;
pub mod view;

pub use initial::*;
pub use model::*;
pub use options::*;
pub use owner_allocation::*;
pub use query::*;
pub use receipt::*;
pub use service::*;
pub use view::*;

pub use crate::rules::RETENTION_SECONDS;
pub const IDENTITY_RETENTION_SECONDS: u64 = 90 * 86_400;
pub const FRESHNESS_SECONDS: u64 = 90;
pub use crate::report_validation::FINALIZATION_DELAY_SECONDS;
pub const REPORT_TTL_SECONDS: u64 = 600;
pub const SOURCE: &str = cma_sandbox_contract::sandbox_metrics::REPORT_SOURCE;
pub const ALGORITHM_VERSION: u32 = 1;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum MetricsError {
    #[cfg_attr(not(verus_keep_ghost), error("retained usage views are not enabled"))]
    ViewDisabled,
    #[cfg_attr(not(verus_keep_ghost), error("usage receipts are not enabled"))]
    ReceiptsDisabled,
    #[cfg_attr(not(verus_keep_ghost), error("{0}"))]
    Invalid(String),
    #[cfg_attr(not(verus_keep_ghost), error("usage authority required"))]
    Forbidden,
    #[cfg_attr(not(verus_keep_ghost), error("usage report or resource not found"))]
    NotFound,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("usage report expired; refresh the report")
    )]
    Expired,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("reporting budget exhausted; retry with a narrower range")
    )]
    Busy,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("usage reporting is temporarily unavailable; retry or use a narrower range")
    )]
    Unavailable,
}
pub type Result<T> = std::result::Result<T, MetricsError>;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod options_tests;

#[cfg(test)]
mod options_regression_tests;

#[cfg(test)]
mod series_tests;

#[cfg(test)]
mod view_tests;

#[cfg(test)]
mod initial_tests;
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl std::fmt::Display for MetricsError { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::error::Error for MetricsError {}
