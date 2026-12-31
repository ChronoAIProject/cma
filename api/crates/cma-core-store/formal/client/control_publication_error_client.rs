use cma_core_store::control_publication_error::rules::*;
use vstd::prelude::*;

verus! {
    fn control(error: Publication<StorageFailure<u64, u64>>) {
        let refused = control_failure::<u64, u64>(Publication::Log(StorageFailure::Capacity));
        assert(refused == ControlFailure::TurnUnsettled); // checks control_publication_failure_rule with control_publication_error_client::control in control_publication_error::control_capacity_and_unsettled_turn_share_the_typed_refusal
        let legacy = control_failure::<u64, u64>(Publication::LegacyTurnUnsettled);
        assert(legacy == ControlFailure::TurnUnsettled);
        let conflict = control_failure::<u64, u64>(Publication::LegacyConflict);
        assert(conflict == ControlFailure::Conflict);
        let domain = control_failure::<u64, u64>(Publication::Log(StorageFailure::Domain(42)));
        assert(domain == ControlFailure::Domain(42));
        let raw = control_failure::<u64, u64>(Publication::Log(StorageFailure::Driver(8u64)));
        assert(raw == ControlFailure::Driver(8u64));
        let selected = control_failure(error);
        assert(error == Publication::LegacyConflict ==> selected == ControlFailure::Conflict);
        match selected {
            ControlFailure::Domain(domain) => assert(error == Publication::Log(StorageFailure::Domain(domain))),
            ControlFailure::Driver(driver) => assert(error == Publication::Log(StorageFailure::Driver(driver))),
            _ => {},
        }
    }

    fn log(error: Publication<u64>) {
        let older = log_failure::<u64>(Publication::LegacyTurnUnsettled);
        assert(older == LogFailure::SequenceConflict); // checks log_publication_failure_rule with control_publication_error_client::log in control_publication_error::log_keeps_original_errors_and_distinguishes_legacy_conflicts
        let conflict = log_failure::<u64>(Publication::LegacyConflict);
        assert(conflict == LogFailure::Conflict);
        let specific = log_failure(Publication::Log(7u64));
        assert(specific == LogFailure::Unchanged(7u64));
        if let LogFailure::Unchanged(returned) = log_failure(error) {
            assert(error == Publication::Log(returned));
        }
    }
}
