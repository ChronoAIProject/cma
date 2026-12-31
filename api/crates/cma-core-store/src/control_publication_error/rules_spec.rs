verus! {
    pub open spec fn control_publication_failure_rule<S, D>(error: Publication<StorageFailure<S, D>>, result: ControlFailure<S, D>) -> bool {
        match result {
            ControlFailure::TurnUnsettled => error == Publication::LegacyTurnUnsettled
                || error == Publication::Log(StorageFailure::Capacity),
            ControlFailure::Conflict => error == Publication::LegacyConflict,
            ControlFailure::Domain(domain) => error == Publication::Log(StorageFailure::Domain(domain)),
            ControlFailure::Driver(driver) => error == Publication::Log(StorageFailure::Driver(driver)),
        }
    }

    pub open spec fn log_publication_failure_rule<L>(error: Publication<L>, result: LogFailure<L>) -> bool {
        match result {
            LogFailure::SequenceConflict => error == Publication::LegacyTurnUnsettled,
            LogFailure::Conflict => error == Publication::LegacyConflict,
            LogFailure::Unchanged(retained) => error == Publication::Log(retained),
        }
    }
}
