use cma_core_store::sandbox_storage::admission_attempts::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {
    pub fn only_a_written_admission_is_committed() {
        let unstarted = admission_attempt_end(AttemptedAdmission::<u8, u16>::NotStarted(1));
        let refused = admission_attempt_end(AttemptedAdmission::<u8, u16>::Refused(2));
        let written = admission_attempt_end(AttemptedAdmission::<u8, u16>::Written(3));
        assert(unstarted == AttemptEnd::<u8, u16>::Refused { abort: false, error: 1 } && refused == AttemptEnd::<u8, u16>::Refused { abort: true, error: 2 } && written == AttemptEnd::<u8, u16>::Commit(3)); // checks admission_attempt_end_rule with admission_attempts_client::only_a_written_admission_is_committed in admission_attempts::only_a_written_admission_is_committed
    }

    pub fn only_own_rows_confirm_a_receipt() {
        let own = settled_commit(Some(StoredAdmission::Own(1u8)), 7u16, true);
        let other = settled_commit(Some(StoredAdmission::Other(2u8)), 7u16, true);
        let unknown = settled_commit(None::<StoredAdmission<u8>>, 7u16, true);
        assert(own == SettledCommit::<u8, u16, bool>::Created { stored: 1, receipt: 7 } && other == SettledCommit::<u8, u16, bool>::Existing(2) && unknown == SettledCommit::<u8, u16, bool>::Unknown(true)); // checks settled_commit_rule with admission_attempts_client::only_own_rows_confirm_a_receipt in admission_attempts::only_own_rows_confirm_a_receipt
    }

    pub fn a_stored_origin_answers_before_the_written_rows() {
        let both = read_back_source(Some(1u8), Some(2u16));
        let stored = read_back_source(Some(1u8), None::<u16>);
        let written = read_back_source(None::<u8>, Some(2u16));
        let nothing = read_back_source(None::<u8>, None::<u16>);
        assert(both == ReadBackSource::<u8, u16>::Stored(1) && stored == ReadBackSource::<u8, u16>::Stored(1) && written == ReadBackSource::<u8, u16>::Written(2) && nothing is Nothing); // checks read_back_source_rule with admission_attempts_client::a_stored_origin_answers_before_the_written_rows in admission_attempts::a_stored_origin_answers_before_the_written_rows
    }

    pub fn the_machine_lane_serves_a_machine() {
        let machine = serving_lane(true, 1u8, 2u8);
        let agent = serving_lane(false, 1u8, 2u8);
        assert(machine == 1 && agent == 2); // checks serving_lane_rule with admission_attempts_client::the_machine_lane_serves_a_machine in admission_attempts::the_machine_lane_serves_a_machine
    }

    pub fn only_a_repeatable_error_loses_an_attempt() {
        let lost = refused_admission_step(RefusedAdmission::<u8, u8, u8>::Driver { transient: true, error: 1 });
        let failed = refused_admission_step(RefusedAdmission::<u8, u8, u8>::Driver { transient: false, error: 2 });
        let asked = refused_admission_step(RefusedAdmission::<u8, u8, u8>::Repeat(4));
        let busy = refused_admission_step(RefusedAdmission::<u8, u8, u8>::LeaseBusy(Some(3)));
        let taken = refused_admission_step(RefusedAdmission::<u8, u8, u8>::Duplicate);
        assert(lost == AdmissionStep::<u8, u8, u8>::Again(1) && asked == AdmissionStep::<u8, u8, u8>::Again(4) && failed == AdmissionStep::<u8, u8, u8>::Unavailable(2) && busy == AdmissionStep::<u8, u8, u8>::Wait(Some(3u8)) && taken is Replay); // checks refused_admission_step_rule with admission_attempts_client::only_a_repeatable_error_loses_an_attempt in admission_attempts::only_a_repeatable_error_loses_an_attempt
    }

    pub fn one_admission_asks_for_one_health_proof() {
        let first = first_health_request(Some(7u8), false);
        let second = first_health_request(Some(8u8), true);
        assert(first == Some(7u8) && second is None); // checks first_health_request_rule with admission_attempts_client::one_admission_asks_for_one_health_proof in admission_attempts::one_admission_asks_for_one_health_proof
    }

    pub fn only_an_early_attempt_waits_for_a_lease() {
        let first = admission_attempt_terms(0, 0);
        let late = admission_attempt_terms(2_500_000_000, 1);
        assert(first.wait_for_prepared_lease && !first.retrying && !late.wait_for_prepared_lease && late.retrying); // checks admission_attempt_terms_rule with admission_attempts_client::only_an_early_attempt_waits_for_a_lease in admission_attempts::only_an_early_attempt_waits_for_a_lease
    }

    pub fn a_lease_is_waited_for_until_the_time_is_over() {
        let start = prepared_lease_pause(0);
        let last = prepared_lease_pause(2_499_999_999);
        let over = prepared_lease_pause(2_500_000_000);
        assert(start == 50_000_000 && last == 1 && over == 0); // checks prepared_lease_pause_rule with admission_attempts_client::a_lease_is_waited_for_until_the_time_is_over in admission_attempts::a_lease_is_waited_for_until_the_time_is_over
    }

    pub fn a_commit_without_a_reply_is_read_back() {
        let unknown = admission_commit_step(CommitResolution::Unknown(5u8));
        let lost = admission_commit_step(CommitResolution::Retry(6u8));
        assert(unknown == AdmissionCommit::ReadBack(5u8) && lost == AdmissionCommit::Again(6u8)); // checks admission_commit_step_rule with admission_attempts_client::a_commit_without_a_reply_is_read_back in admission_attempts::a_commit_without_a_reply_is_read_back
    }
}
