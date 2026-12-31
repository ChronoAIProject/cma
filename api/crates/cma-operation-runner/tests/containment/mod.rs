use cma_operation_runner::agent_ownership::RetirementIntent;
use cma_operation_runner::containment::{retirement_start, RetirementStart};

#[test]
fn retirement_releases_displacement_only_for_cooperative_admission() {
    assert_eq!(
        retirement_start(true, RetirementIntent::Inactive),
        RetirementStart::Inactive
    );
    assert_eq!(
        retirement_start(true, RetirementIntent::Cooperative),
        RetirementStart::ReleaseDisplacedThenCooperate
    );
    for intent in [RetirementIntent::Inactive, RetirementIntent::Cooperative] {
        assert_eq!(retirement_start(false, intent), RetirementStart::Keep);
    }
}
