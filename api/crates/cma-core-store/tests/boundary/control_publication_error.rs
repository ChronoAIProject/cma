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
