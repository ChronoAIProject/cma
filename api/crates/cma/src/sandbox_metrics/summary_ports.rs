//! Fleet summary assembly and application report fixtures.

pub(super) use cma_usage::fleet_summary::Fleet;

#[cfg(test)]
use layer2_core::sandbox_metrics::{model, series, *};

#[cfg(test)]
#[path = "summary_tests.rs"]
mod tests;
