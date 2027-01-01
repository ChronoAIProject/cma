use cma_core_store::control_publication_error::rules::*;

#[test]
fn control_capacity_and_unsettled_turn_share_the_typed_refusal() {
    let project = control_failure::<&str, u64>;
    assert_eq!(
        project(Publication::Log(StorageFailure::Capacity)),
        ControlFailure::TurnUnsettled
    );
    assert_eq!(
        project(Publication::LegacyTurnUnsettled),
        ControlFailure::TurnUnsettled
    );
    assert_eq!(
        project(Publication::LegacyConflict),
        ControlFailure::Conflict
    );
    assert_eq!(
        project(Publication::Log(StorageFailure::Domain("domain"))),
        ControlFailure::Domain("domain")
    );
    assert_eq!(
        project(Publication::Log(StorageFailure::Driver(8))),
        ControlFailure::Driver(8)
    );
}

#[test]
fn log_keeps_original_errors_and_distinguishes_legacy_conflicts() {
    let project = log_failure::<&str>;
    assert_eq!(
        project(Publication::LegacyTurnUnsettled),
        LogFailure::SequenceConflict
    );
    assert_eq!(project(Publication::LegacyConflict), LogFailure::Conflict);
    assert_eq!(
        project(Publication::Log("timeout")),
        LogFailure::Unchanged("timeout")
    );
}

#[test]
fn concrete_publication_errors_keep_domain_and_driver_values() {
    use cma_core_store::{
        agent_log_segments::TransactionLogError, control_publication_error::PublicationError,
    };
    use layer2_core::sandbox::store::SandboxStoreError;

    assert!(matches!(
        PublicationError::from(SandboxStoreError::AgentLogCapacityExceeded).into_control(),
        ControlFailure::TurnUnsettled
    ));
    assert!(matches!(
        PublicationError::LegacyTurnUnsettled.into_control(),
        ControlFailure::TurnUnsettled
    ));
    assert!(matches!(
        PublicationError::LegacyConflict.into_control(),
        ControlFailure::Conflict
    ));
    assert!(matches!(
        PublicationError::from(SandboxStoreError::Corrupt("retained domain evidence".into()))
            .into_control(),
        ControlFailure::Domain(SandboxStoreError::Corrupt(detail))
            if detail == "retained domain evidence"
    ));

    let driver = mongodb::error::Error::custom("retained driver evidence");
    let routed = PublicationError::from(TransactionLogError::Driver(driver)).into_control();
    let ControlFailure::Driver(driver) = routed else {
        panic!("the original driver error was reclassified");
    };
    assert_eq!(
        driver.get_custom::<&str>().copied(),
        Some("retained driver evidence")
    );

    assert!(matches!(
        PublicationError::LegacyTurnUnsettled.into_log(),
        TransactionLogError::Domain(SandboxStoreError::SequenceConflict)
    ));
    assert!(matches!(
        PublicationError::LegacyConflict.into_log(),
        TransactionLogError::Domain(SandboxStoreError::Conflict)
    ));
    assert!(matches!(
        PublicationError::from(SandboxStoreError::AgentLogCapacityExceeded).into_log(),
        TransactionLogError::Domain(SandboxStoreError::AgentLogCapacityExceeded)
    ));
    let driver = mongodb::error::Error::custom("retained log driver evidence");
    let TransactionLogError::Driver(driver) =
        PublicationError::from(TransactionLogError::Driver(driver)).into_log()
    else {
        panic!("the original log driver error was reclassified");
    };
    assert_eq!(
        driver.get_custom::<&str>().copied(),
        Some("retained log driver evidence")
    );
}
