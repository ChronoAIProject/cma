use cma_core_store::agent_capacity_recovery::observations::rules::*;
use vstd::prelude::*;

verus! {

fn only_code_fifty_is_a_deadline() {
    let expired = driver_failure(Some(50));
    let command = driver_failure(Some(2));
    let network = driver_failure(None);
    assert(expired is Deadline && command is Driver && network is Driver); // checks recovery_driver_failure_rule with recovery_observations_client::only_code_fifty_is_a_deadline in recovery_observations::labels_follow_the_reported_result
}

fn a_blocked_preflight_is_refused() {
    let eligible = preflight_cohort(ReportedDisposition::EvidenceRequired);
    let finished = preflight_cohort(ReportedDisposition::TerminalPreserved);
    let blocked = preflight_cohort(ReportedDisposition::LeaseActive);
    assert(eligible == (Stage::Eligible, Outcome::Observed) && finished == (Stage::Skipped, Outcome::Observed) && blocked == (Stage::Blocked, Outcome::Refused)); // checks recovery_preflight_cohort_rule with recovery_observations_client::a_blocked_preflight_is_refused in recovery_observations::labels_follow_the_reported_result
}

fn an_uncertain_commit_is_not_counted_as_committed(stage: Stage) {
    let recorded = commit_cohort(stage, ReportedCommit::Recorded);
    let unknown = commit_cohort(stage, ReportedCommit::Unknown);
    let aborted = commit_cohort(stage, ReportedCommit::KnownAbort);
    let failed = commit_cohort(stage, ReportedCommit::Failed);
    let foreign = commit_cohort(stage, ReportedCommit::Unauthorized);
    assert(recorded == Some((stage, Outcome::Committed)) && unknown == Some((Stage::Blocked, Outcome::Unknown)) && aborted == Some((Stage::Blocked, Outcome::KnownAbort)) && failed == Some((Stage::Blocked, Outcome::Refused)) && foreign is None); // checks recovery_commit_cohort_rule with recovery_observations_client::an_uncertain_commit_is_not_counted_as_committed in recovery_observations::labels_follow_the_reported_result
}

}
