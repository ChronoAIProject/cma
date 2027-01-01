use cma_core_store::{
    agent_log_segments::TransactionLogError,
    agent_titles::write_errors::{
        map_domain, map_reconciliation_log, map_transaction_log, ApplyError,
    },
};
use layer2_core::sandbox::{store::SandboxStoreError, AgentTitleStoreError};

fn driver() -> TransactionLogError {
    TransactionLogError::Driver(mongodb::error::Error::custom("private detail"))
}

#[test]
fn a_driver_error_stays_apart_from_a_store_failure() {
    assert!(matches!(
        map_domain(SandboxStoreError::NotFound),
        ApplyError::Domain(AgentTitleStoreError::NotFound)
    ));
    assert!(matches!(
        map_transaction_log(TransactionLogError::Domain(
            SandboxStoreError::SequenceConflict
        )),
        ApplyError::Domain(AgentTitleStoreError::SequenceConflict)
    ));
    let ApplyError::Driver(error) = map_transaction_log(driver()) else {
        panic!("a driver error must stay a driver error");
    };
    assert_eq!(error.get_custom::<&str>().copied(), Some("private detail"));
}

#[test]
fn a_reconciliation_hides_only_the_driver_error() {
    assert!(matches!(
        map_reconciliation_log(TransactionLogError::Domain(SandboxStoreError::InvalidPage)),
        AgentTitleStoreError::InvalidPage
    ));
    assert!(matches!(
        map_reconciliation_log(driver()),
        AgentTitleStoreError::Unavailable
    ));
}
