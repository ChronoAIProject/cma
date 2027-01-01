use cma_core_store::sandbox_transactions::operator_recovery_rules::{
    admission_event_is_proved, one_comparison, operator_admission_is_proved, operator_recovery_step,
    original_lease_is_restored, OperatorAdmission, RecoveryStep,
};
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus};
use vstd::prelude::*;

verus! {
    pub fn only_the_own_retirement_goes_on(own: &str, other: &str, fence: u64, later: u64)
        requires own@ != other@, fence != later,
    {
        let sealed = operator_recovery_step(Some((MajorOpKind::RetireSandbox, own, fence)), own, fence, true);
        let unsealed = operator_recovery_step(Some((MajorOpKind::RetireSandbox, own, fence)), own, fence, false);
        let foreign = operator_recovery_step(Some((MajorOpKind::RetireSandbox, other, fence)), own, fence, true);
        let replaced = operator_recovery_step(Some((MajorOpKind::RetireSandbox, own, later)), own, fence, true);
        let pausing = operator_recovery_step(Some((MajorOpKind::PauseSandbox, own, fence)), own, fence, false);
        let idle = operator_recovery_step(None, own, fence, true);
        assert(sealed is Replay && unsealed is Prepare && foreign is Conflict && replaced is Conflict && pausing is Conflict && idle is Conflict); // checks operator_recovery_step_rule with operator_recovery_client::only_the_own_retirement_goes_on in operator_recovery::only_the_own_retirement_is_replayed_or_prepared
    }

    pub fn every_part_of_the_admission_is_needed(own: &str, other: &str, revision: u64, fence: u64, later: u64)
        requires own@ != other@, fence != later, revision < u64::MAX,
    {
        let facts = OperatorAdmission {
            status: SandboxStatus::Retiring, revision: revision + 1, predecessor_revision: revision, derived_operation: own,
            admitted_operation: own, admitted_fence: fence, lease_operation: own, lease_fence: fence,
            expected_debts: false, no_effect_proofs: false,
        };
        let proved = operator_admission_is_proved(&facts);
        let paused = operator_admission_is_proved(&OperatorAdmission { status: SandboxStatus::Paused, ..facts });
        let same_revision = operator_admission_is_proved(&OperatorAdmission { revision, ..facts });
        let last = operator_admission_is_proved(&OperatorAdmission { predecessor_revision: u64::MAX, ..facts });
        let derived = operator_admission_is_proved(&OperatorAdmission { derived_operation: other, ..facts });
        let leased = operator_admission_is_proved(&OperatorAdmission { lease_operation: other, ..facts });
        let fenced = operator_admission_is_proved(&OperatorAdmission { admitted_fence: later, ..facts });
        let debts = operator_admission_is_proved(&OperatorAdmission { expected_debts: true, ..facts });
        let effects = operator_admission_is_proved(&OperatorAdmission { no_effect_proofs: true, ..facts });
        assert(proved && !paused && !same_revision && !last && !derived && !leased && !fenced && !debts && !effects); // checks operator_admission_rule with operator_recovery_client::every_part_of_the_admission_is_needed in operator_recovery::every_part_of_an_admission_is_needed
    }

    pub fn only_the_whole_original_lease_is_restored<L, F: Copy + FnOnce(&L, &L) -> bool>(original: &L, foreign: &L, same: F)
        requires
            same.requires((original, original)), one_comparison(same, original, original), same.ensures((original, original), true),
            same.requires((foreign, original)), one_comparison(same, foreign, original), same.ensures((foreign, original), false),
    {
        let unread = |admitted: &L, stored: &L| -> (same: bool) requires false, { true };
        let restored = original_lease_is_restored(Some(original), original, same);
        let changed = original_lease_is_restored(Some(foreign), original, same);
        let refused = original_lease_is_restored(None, original, unread);
        assert(restored && !changed && !refused); // checks original_lease_rule with operator_recovery_client::only_the_whole_original_lease_is_restored in operator_recovery::a_request_without_a_lease_is_compared_with_nothing
    }

    pub fn only_the_recorded_change_proves_the_admission(own: &str, other: &str)
        requires own@ != other@,
    {
        let change = Some((SandboxStatus::Paused, SandboxStatus::Retiring));
        let proved = admission_event_is_proved(own, change, own, SandboxStatus::Paused);
        let foreign = admission_event_is_proved(other, change, own, SandboxStatus::Paused);
        let earlier = admission_event_is_proved(own, change, own, SandboxStatus::Active);
        let ended = admission_event_is_proved(own, Some((SandboxStatus::Paused, SandboxStatus::Retired)), own, SandboxStatus::Paused);
        let unrelated = admission_event_is_proved(own, None, own, SandboxStatus::Paused);
        assert(proved && !foreign && !earlier && !ended && !unrelated); // checks admission_event_rule with operator_recovery_client::only_the_recorded_change_proves_the_admission in operator_recovery::only_the_recorded_change_of_status_proves_an_admission
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::operator_recovery_rules::*;

    /// The same inputs have one answer.
    proof fn original_lease_is_restored_has_one_answer<L, Call2: FnOnce(&L, &L) -> bool>(
        admitted: Option<&L>, stored: &L, same: Call2, one: bool, other: bool,
    )
        requires
            admitted matches Some(lease) ==> same.requires((lease, stored)) && one_comparison(same, lease, stored),
            original_lease_rule(admitted, stored, same, one),
            original_lease_rule(admitted, stored, same, other),
        ensures
            one == other,
    {
    }
}
