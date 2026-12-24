//! Definitions that move to `cma-core-store`.

use super::*;

pub fn unavailable(error: impl std::fmt::Display) -> MetricsError {
    tracing::warn!(target: "cma::store::usage_reports", error=%error,"reporting store unavailable");
    MetricsError::Unavailable
}
