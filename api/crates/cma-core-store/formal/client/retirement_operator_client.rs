use cma_core_store::sandbox_storage::retirement_operator::*;
use cma_sandbox_domain::{lease::{LeaseObservation, MajorOpKind}, status::SandboxStatus, OpExecPhase};
use vstd::prelude::*;

verus! {
    fn held(id: &str, kind: MajorOpKind, fence: u64) -> (observed: LeaseObservation<'_>)
        ensures observed.id@ == id@, observed.kind == kind, observed.fence == fence,
    {
        LeaseObservation {
            id, kind, fence, owner: "holder", until_ms: 300, deadline_ms: 930,
            phase: OpExecPhase::Executing, origin: 17,
        }
    }

    pub fn check_operator_retirement_read() {
        let failure = operator_retirement_read(Err::<Option<u64>, u16>(23));
        assert(failure matches OperatorRetirementRead::Failed(error) && error == 23); // checks operator_retirement_read_rule as operator_retirement_read with retirement_operator_client::check_operator_retirement_read in retirement_operator::operator_recovery_keeps_original_target_and_refusal_order
        let absent = operator_retirement_read(Ok::<Option<u64>, u16>(None));
        let found = operator_retirement_read(Ok::<Option<u64>, u16>(Some(79)));
        assert(absent is Missing);
        assert(found matches OperatorRetirementRead::Found(row) && row == 79);
    }

    pub fn check_operator_seal_route() {
        proof { reveal_strlit("retire"); reveal_strlit("foreign"); }
        let recover = operator_seal_route(Some((101u64, LeaseObservation {
            id: "retire", kind: MajorOpKind::RetireSandbox, fence: 31, owner: "holder", until_ms: 300,
            deadline_ms: 930, phase: OpExecPhase::Executing, origin: 17,
        })), "retire", 31, false);
        assert(recover matches OperatorSealRoute::Recover(lease) && lease == 101); // checks operator_seal_route_rule as operator_seal_route with retirement_operator_client::check_operator_seal_route in retirement_operator::operator_recovery_keeps_original_target_and_refusal_order
        let sealed_lease = held("retire", MajorOpKind::RetireSandbox, 31);
        let sealed = operator_seal_route(Some((107u64, sealed_lease)), "retire", 31, true);
        let stale_lease = held("retire", MajorOpKind::RetireSandbox, 31);
        let stale = operator_seal_route(Some((103u64, stale_lease)), "retire", 17, true);
        let foreign_lease = held("foreign", MajorOpKind::RetireSandbox, 31);
        let foreign = operator_seal_route(Some((105u64, foreign_lease)), "retire", 31, false);
        let other_kind_lease = held("retire", MajorOpKind::PauseSandbox, 31);
        let other_kind = operator_seal_route(Some((109u64, other_kind_lease)), "retire", 31, false);
        let absent = operator_seal_route(None::<(u64, LeaseObservation<'_>)>, "retire", 31, true);
        assert(sealed matches OperatorSealRoute::ReadSeal(lease) && lease == 107);
        assert(stale is Conflict && foreign is Conflict && other_kind is Conflict && absent is Conflict);
    }

    pub fn check_operator_unsealed_admission() {
        proof { reveal_strlit("retire"); reveal_strlit("foreign"); }
        let original = OperatorAdmissionEvidence {
            status: SandboxStatus::Retiring, predecessor_revision: 17, current_revision: 18,
            original_operation: "retire", admission_operation: "retire", lease_operation: "retire",
            admission_fence: 31, lease_fence: 31, has_expected_debts: false, has_no_effect_proofs: false,
        };
        let has_debt = operator_unsealed_admission(OperatorAdmissionEvidence { has_expected_debts: true, ..original });
        assert(!has_debt); // checks operator_unsealed_admission_rule as operator_unsealed_admission with retirement_operator_client::check_operator_unsealed_admission in retirement_operator::operator_recovery_keeps_original_target_and_refusal_order
        let accepted = operator_unsealed_admission(original);
        let has_no_effect = operator_unsealed_admission(OperatorAdmissionEvidence { has_no_effect_proofs: true, ..original });
        let wrong_status = operator_unsealed_admission(OperatorAdmissionEvidence { status: SandboxStatus::Paused, ..original });
        let wrong_revision = operator_unsealed_admission(OperatorAdmissionEvidence { current_revision: 19, ..original });
        let overflow = operator_unsealed_admission(OperatorAdmissionEvidence { predecessor_revision: u64::MAX, current_revision: 0, ..original });
        let wrong_original = operator_unsealed_admission(OperatorAdmissionEvidence { original_operation: "foreign", ..original });
        let wrong_lease = operator_unsealed_admission(OperatorAdmissionEvidence { lease_operation: "foreign", ..original });
        let wrong_fence = operator_unsealed_admission(OperatorAdmissionEvidence { lease_fence: 17, ..original });
        assert(accepted && !has_no_effect && !wrong_status && !wrong_revision && !overflow);
        assert(!wrong_original && !wrong_lease && !wrong_fence);
    }

    pub fn check_operator_admitted_at() {
        let at = operator_admitted_at(930, 230);
        assert(at == Some(700)); // checks operator_admitted_at_rule as operator_admitted_at with retirement_operator_client::check_operator_admitted_at in retirement_operator::operator_recovery_keeps_original_target_and_refusal_order
        let negative = operator_admitted_at(10, 17);
        let lower = operator_admitted_at(i64::MIN, 1);
        let upper = operator_admitted_at(i64::MAX, -1);
        assert((negative matches Some(at) && at == -7) && lower is None && upper is None);
    }

    pub fn check_operator_rebuilt_lease() {
        let different = operator_rebuilt_lease_matches(OperatorRebuiltLease::Seal { exact: false });
        assert(!different); // checks operator_rebuilt_lease_matches_rule as operator_rebuilt_lease_matches with retirement_operator_client::check_operator_rebuilt_lease in retirement_operator::operator_recovery_keeps_original_target_and_refusal_order
        let exact = operator_rebuilt_lease_matches(OperatorRebuiltLease::Seal { exact: true });
        let refused = operator_rebuilt_lease_matches(OperatorRebuiltLease::Refused);
        let replayed = operator_rebuilt_lease_matches(OperatorRebuiltLease::Replay);
        assert(exact && !refused && !replayed);
    }

    pub fn check_operator_admission_event() {
        proof { reveal_strlit("sandbox"); reveal_strlit("foreign"); }
        let transition = Some((SandboxStatus::Paused, SandboxStatus::Retiring));
        let foreign = operator_admission_event_matches("foreign", "sandbox", transition, SandboxStatus::Paused);
        assert(!foreign); // checks operator_admission_event_matches_rule as operator_admission_event_matches with retirement_operator_client::check_operator_admission_event in retirement_operator::operator_recovery_keeps_original_target_and_refusal_order
        let exact = operator_admission_event_matches("sandbox", "sandbox", transition, SandboxStatus::Paused);
        let wrong_from = operator_admission_event_matches("sandbox", "sandbox", transition, SandboxStatus::Active);
        let wrong_to = operator_admission_event_matches("sandbox", "sandbox", Some((SandboxStatus::Paused, SandboxStatus::Retired)), SandboxStatus::Paused);
        let absent = operator_admission_event_matches("sandbox", "sandbox", None, SandboxStatus::Paused);
        assert(exact && !wrong_from && !wrong_to && !absent);
    }
}
