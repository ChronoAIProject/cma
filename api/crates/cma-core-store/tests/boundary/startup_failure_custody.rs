use cma_core_store::agent_log_segments::startup_failure_rules::{failure_custody, FailureCustody};

#[test]
fn a_failed_startup_pins_only_the_parents_of_its_claimed_agent() {
    for (claimed, pinned, custody) in [
        (true, None, FailureCustody::PinParents),
        (true, Some(true), FailureCustody::Held),
        (true, Some(false), FailureCustody::Superseded),
        (false, None, FailureCustody::Superseded),
        (false, Some(true), FailureCustody::Superseded),
        (false, Some(false), FailureCustody::Superseded),
    ] {
        assert_eq!(
            failure_custody(claimed, pinned),
            custody,
            "{claimed} {pinned:?}"
        );
    }
}
