//! Definitions that move to `cma-usage`.

use super::*;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Observation {
    pub pending: u64,
    pub expected: u64,
    pub drift: i64,
}

pub(in super::super) enum Error {
    Driver(mongodb::error::Error),
    Domain(StoreError),
}

impl From<mongodb::error::Error> for Error {
    fn from(value: mongodb::error::Error) -> Self {
        Self::Driver(value)
    }
}

impl From<StoreError> for Error {
    fn from(value: StoreError) -> Self {
        Self::Domain(value)
    }
}

pub(in super::super) fn report_drift(observation: &Observation) {
    if observation.drift != 0 {
        tracing::warn!(target: "cma::admission", event = "pending_launch_homes_drift",
            pending_launch_homes = observation.pending,
            expected_pending_launch_homes = observation.expected,
            pending_launch_homes_drift = observation.drift,
            "pending Launch home counter differs from reserved receipts");
    }
}
