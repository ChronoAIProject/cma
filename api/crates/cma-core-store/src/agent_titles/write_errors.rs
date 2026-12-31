//! Preserve title transaction and reconciliation error classifications.
use layer2_core::sandbox::{store::SandboxStoreError, AgentTitleStoreError};

use super::map_store_error;
use crate::agent_log_segments::TransactionLogError;

pub mod rules;

use rules::title_reconciliation_error;

/// Why one attempt to write a title stopped.
pub enum ApplyError {
    Domain(AgentTitleStoreError),
    Driver(mongodb::error::Error),
}

// formal: core — Give the store failure its title error and keep it apart from a driver error. | agent_titles::rules::title_failure
pub fn map_domain(error: SandboxStoreError) -> ApplyError {
    ApplyError::Domain(map_store_error(error))
}

// formal: blocked — Give a store failure its title error and keep a driver error unchanged. | Layer 2 store error and MongoDB driver error | The verifier does not see the errors; the test passes both kinds. | title_write_errors::a_driver_error_stays_apart_from_a_store_failure
pub fn map_transaction_log(error: TransactionLogError) -> ApplyError {
    match error {
        TransactionLogError::Domain(error) => map_domain(error),
        TransactionLogError::Driver(error) => ApplyError::Driver(error),
    }
}

// formal: core — Pass the title error or the driver error of the log to the selection. | agent_titles::write_errors::rules::title_reconciliation_error
pub fn map_reconciliation_log(error: TransactionLogError) -> AgentTitleStoreError {
    let observed = match map_transaction_log(error) {
        ApplyError::Domain(error) => Ok(error),
        ApplyError::Driver(error) => Err(error),
    };
    title_reconciliation_error(observed, AgentTitleStoreError::Unavailable)
}
