use cma_operation_runner::fenced_timeout::restart_agent_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_restart_timer() {
    let tied = restart_timer(45_000, 40_999, 1_000_000);
    assert(tied == RestartTimer::Cutoff { remaining_ms: 1 }); // checks restart_timer_result with restart_agent_client::check_restart_timer in fenced_timeout::restart_agent::restart_cutoff_wins_ties_and_never_extends
    let result_1 = restart_timer(45_000, 40_999, 999_999);
    assert(result_1 is OpenTimeout);
    let result_2 = restart_timer(45_000, 41_000, 0);
    assert(result_2 is Rollback);
    let result_3 = restart_timer(i64::MIN, i64::MIN, 0);
    assert(result_3 is Rollback);
    let result_4 = restart_timer(i64::MAX, i64::MIN, u128::MAX);
    assert(result_4 == RestartTimer::Cutoff { remaining_ms: i64::MAX as u64 });
}

pub fn check_restart_observation() {
    let revoked = restart_observation(RestartObservation::<u8, u8>::AccessRevoked);
    assert(revoked is Superseded); // checks restart_observation_result with restart_agent_client::check_restart_observation in fenced_timeout::restart_agent::restart_only_samples_recoverable_results
    let result_5 = restart_observation(RestartObservation::<u8, u8>::StaleFence);
    assert(result_5 is StaleFence);
    let result_6 = restart_observation(RestartObservation::<u8, u8>::CutoffTimer);
    assert(result_6 is Rollback);
    let result_7 = restart_observation(RestartObservation::<u8, u8>::Attached(9));
    assert(result_7 == RestartAction::Continue(9));
    let result_8 = restart_observation(RestartObservation::<u8, u8>::Failed(7));
    assert(result_8 == RestartAction::SampleClock(RestartPending::Failed(7)));
    let result_9 = restart_observation(RestartObservation::<u8, u8>::OpenTimer);
    assert(result_9 == RestartAction::SampleClock(RestartPending::OpenTimer));
    let result_10 = restart_observation(RestartObservation::<u8, u8>::Custody(CustodyLoss::Expired));
    assert(result_10 == RestartAction::SampleClock(RestartPending::Custody(CustodyLoss::Expired)));
}

pub fn check_restart_recovery() {
    let pending = RestartPending::<u8>::Custody(CustodyLoss::Withdrawn);
    let at_cutoff = restart_recovery(&pending, 41_000, Ok::<i64, u8>(41_000));
    assert(at_cutoff == Ok(RestartRecovery::Rollback)); // checks restart_recovery_result with restart_agent_client::check_restart_recovery in fenced_timeout::restart_agent::restart_cutoff_precedes_custody_refusal
    let result_11 = restart_recovery(&pending, 41_000, Ok::<i64, u8>(40_999));
    assert(result_11 == Ok(RestartRecovery::StaleFence));
    let result_12 = restart_recovery(&pending, 41_000, Err::<i64, u8>(5));
    assert(result_12 == Err(5));
    let result_13 = restart_recovery(&RestartPending::<u8>::Custody(CustodyLoss::Expired), 41_000, Ok::<i64, u8>(40_999));
    assert(result_13 == Ok(RestartRecovery::Retry));
}

pub fn check_restart_generation() {
    let next = restart_generation(Some(41));
    assert(next == Some(42)); // checks restart_generation_result with restart_agent_client::check_restart_generation in fenced_timeout::restart_agent::restart_generation_requires_a_representable_successor
    let result_14 = restart_generation(None);
    assert(result_14 is None);
    let result_15 = restart_generation(Some(u64::MAX));
    assert(result_15 is None);
}

pub fn check_restart_publication() {
    let superseded = restart_publication(RestartReady::<u8>::Superseded);
    assert(superseded is ReleaseAndSample); // checks restart_publication_result with restart_agent_client::check_restart_publication in fenced_timeout::restart_agent::restart_ready_releases_before_sampling
    let result_16 = restart_publication(RestartReady::<u8>::StaleFence);
    assert(result_16 is ReleaseStale);
    let result_17 = restart_publication(RestartReady::<u8>::Applied);
    assert(result_17 is Activate);
    let result_18 = restart_publication(RestartReady::<u8>::Failed(3));
    assert(result_18 == RestartPublication::ReleaseFailed(3));
}

pub fn check_restart_followup() {
    let failed = restart_followup(Err::<(), u8>(3));
    assert(failed is RecoverAttachment); // checks restart_followup_result with restart_agent_client::check_restart_followup in fenced_timeout::restart_agent::restart_activation_has_one_followup
    let result_19 = restart_followup(Ok::<(), u8>(()));
    assert(result_19 is RecordChoices);
}

pub fn check_restart_skew() {
    let edge = restart_skew_ms(41_000, 39_000);
    assert(edge == Some(2_001)); // checks restart_skew_result with restart_agent_client::check_restart_skew in fenced_timeout::restart_agent::restart_skew_retries_only_inside_tolerance
    let result_20 = restart_skew_ms(41_000, 38_999);
    assert(result_20 is None);
    let result_21 = restart_skew_ms(41_000, 41_000);
    assert(result_21 is None);
    let result_22 = restart_skew_ms(41_000, 40_999);
    assert(result_22 == Some(2));
}

pub fn check_restart_attachment() {
    let refused = restart_attachment_step(Some(8), Some(false), Some(Ok::<u8, u8>(13)));
    assert(refused is ReserveRollback); // checks restart_attachment_rule with restart_agent_client::check_restart_attachment in fenced_timeout::restart_agent::restart_requires_capability_then_fresh_attachment_custody
    let missing = restart_attachment_step(None, Some(false), None::<Result<u8, u8>>);
    assert(missing is GenerationConflict);
    let gated = restart_attachment_step(Some(8), None, Some(Ok::<u8, u8>(13)));
    assert(gated is CheckCapability);
    let read = restart_attachment_step(Some(8), Some(true), None::<Result<u8, u8>>);
    assert(read is ReadCustody);
    let lost = restart_attachment_step(Some(8), Some(true), Some(Err::<u8, u8>(9)));
    assert(lost == RestartAttachmentStep::RefuseCustody(9));
    let stage = restart_attachment_step(Some(8), Some(true), Some(Ok::<u8, u8>(13)));
    assert(stage == RestartAttachmentStep::Stage { generation: 8, lease: 13 });
}

pub fn check_restart_entry() {
    let equality = restart_entry(false, 45_000, Some(Ok::<_, u8>(41_000)));
    assert(equality is ReserveRollback); // checks restart_entry_rule with restart_agent_client::check_restart_entry in fenced_timeout::restart_agent::restart_resume_skips_clock_and_equality_reserves
    let sample = restart_entry(false, 45_000, None::<Result<i64, u8>>);
    assert(sample is SampleClock);
    let before = restart_entry(false, 45_000, Some(Ok::<_, u8>(40_999)));
    assert(before is Execute);
    let resume = restart_entry(true, 45_000, Some(Err::<i64, u8>(17)));
    assert(resume is ResumeRollback);
    let bad_clock = restart_entry(false, 45_000, Some(Err::<i64, u8>(17)));
    assert(bad_clock == RestartEntry::InvalidClock(17));
}

}
