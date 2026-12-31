use cma_core_store::{
    agent_admission_errors::ApplyError, agent_log_segments::TransactionLogError,
    sandbox_storage::event_append::EventAppendError,
    sandbox_transactions::ApplyError as SandboxWriteError,
};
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

#[test]
fn each_log_error_keeps_its_category() {
    for (error, category, payload) in [
        (
            TransactionLogError::Domain(SandboxStoreError::Corrupt("domain payload".into())),
            "domain",
            "domain payload",
        ),
        (
            TransactionLogError::Driver(mongodb::error::Error::custom("driver payload")),
            "driver",
            "driver payload",
        ),
    ] {
        // A new category does not compile here until this table names it.
        let named = match &error {
            TransactionLogError::Domain(_) => "domain",
            TransactionLogError::Driver(_) => "driver",
        };
        assert_eq!(named, category);
        let answer = match ApplyError::from(error) {
            ApplyError::Domain(SandboxStoreError::Corrupt(detail)) => ("domain", detail),
            ApplyError::Driver(error) => (
                "driver",
                error.get_custom::<&str>().copied().unwrap_or("").into(),
            ),
            _ => ("other", String::new()),
        };
        assert_eq!(answer, (category, payload.to_string()));
    }
}

#[test]
fn each_event_error_keeps_its_category() {
    let domain = EventAppendError::Domain(SandboxStoreError::SequenceConflict);
    assert!(matches!(
        ApplyError::from(domain),
        ApplyError::Domain(SandboxStoreError::SequenceConflict)
    ));
    let driver = EventAppendError::Driver(mongodb::error::Error::custom("event driver"));
    let ApplyError::Driver(driver) = ApplyError::from(driver) else {
        panic!("the original driver error was reclassified");
    };
    assert_eq!(driver.get_custom::<&str>().copied(), Some("event driver"));
}

#[test]
fn each_sandbox_write_error_keeps_its_category() {
    let domain = SandboxWriteError::Domain(SandboxStoreError::Duplicate);
    assert!(matches!(
        ApplyError::from(domain),
        ApplyError::Domain(SandboxStoreError::Duplicate)
    ));
    let driver = SandboxWriteError::Driver(mongodb::error::Error::custom("write driver"));
    let ApplyError::Driver(driver) = ApplyError::from(driver) else {
        panic!("the original driver error was reclassified");
    };
    assert_eq!(driver.get_custom::<&str>().copied(), Some("write driver"));
}

#[test]
fn admission_helper_errors_keep_original_category_and_converter() {
    use cma_core_store::agent_admission_errors::{helper_error::HelperError, rules::step_error};

    fn convert(error: mongodb::error::Error) -> SandboxStoreError {
        assert_eq!(error.get_custom::<&str>().copied(), Some("helper driver"));
        SandboxStoreError::Unavailable("exact converted driver".into())
    }

    let kept = step_error(HelperError::from(SandboxStoreError::Conflict), convert);
    assert!(!kept.converted && kept.error == SandboxStoreError::Conflict);
    let source = mongodb::error::Error::custom("helper driver");
    assert!(step_error(HelperError::Driver(source), convert).converted);
    let original = HelperError::from(SandboxStoreError::Conflict);
    assert_eq!(
        original.into_store_error(convert),
        SandboxStoreError::Conflict
    );
    assert_eq!(
        HelperError::Driver(mongodb::error::Error::custom("helper driver"))
            .into_store_error(convert),
        SandboxStoreError::Unavailable("exact converted driver".into())
    );
    let original = HelperError::from(SandboxStoreError::Corrupt("helper domain".into()));
    assert!(
        matches!(ApplyError::from(original), ApplyError::Domain(SandboxStoreError::Corrupt(detail)) if detail == "helper domain")
    );
    let original = HelperError::Driver(mongodb::error::Error::custom("helper driver"));
    let ApplyError::Driver(error) = ApplyError::from(original) else {
        panic!("the original helper driver error was reclassified");
    };
    assert_eq!(error.get_custom::<&str>().copied(), Some("helper driver"));
}

#[test]
fn each_guarded_error_keeps_its_category() {
    use cma_core_store::{
        agent_admission_errors::helper_error::HelperError, guarded::GuardedWriteError,
    };
    for (error, category, payload) in [
        (
            GuardedWriteError::Invalid("refused evidence".into()),
            "corrupt",
            "refused evidence",
        ),
        (
            GuardedWriteError::Mongo(mongodb::error::Error::custom("driver payload")),
            "driver",
            "driver payload",
        ),
    ] {
        // A new category does not compile here until this table names it.
        let named = match &error {
            GuardedWriteError::Invalid(_) => "corrupt",
            GuardedWriteError::Mongo(_) => "driver",
        };
        assert_eq!(named, category);
        let answer = match HelperError::from(error) {
            HelperError::Domain(SandboxStoreError::Corrupt(detail)) => ("corrupt", detail),
            HelperError::Driver(error) => (
                "driver",
                error.get_custom::<&str>().copied().unwrap_or("").into(),
            ),
            HelperError::Domain(_) => ("other", String::new()),
        };
        assert_eq!(answer, (category, payload.to_string()));
    }
}
