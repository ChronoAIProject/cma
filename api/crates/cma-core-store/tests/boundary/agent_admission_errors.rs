use cma_core_store::{agent_admission_errors::ApplyError, agent_log_segments::TransactionLogError};
use layer2_core::sandbox::store::SandboxStoreError;

#[test]
fn admission_errors_preserve_original_category_and_payload() {
    for error in [
        ApplyError::from(SandboxStoreError::Corrupt("admission source".into())),
        ApplyError::from(TransactionLogError::Domain(SandboxStoreError::Corrupt(
            "admission source".into(),
        ))),
    ] {
        assert!(
            matches!(error, ApplyError::Domain(SandboxStoreError::Corrupt(detail)) if detail == "admission source")
        );
    }
    let source = mongodb::error::Error::custom("admission driver");
    let ApplyError::Driver(driver) = ApplyError::from(TransactionLogError::Driver(source)) else {
        panic!("the original driver error was reclassified");
    };
    assert_eq!(
        driver.get_custom::<&str>().copied(),
        Some("admission driver")
    );
}
