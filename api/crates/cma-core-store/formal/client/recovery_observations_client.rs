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

fn each_phase_has_its_own_label() {
    let n0 = phase_label(Phase::Presence);
    let n1 = phase_label(Phase::AdmittedQuery);
    let n2 = phase_label(Phase::ExpiredQuery);
    let n3 = phase_label(Phase::CandidateValidation);
    assert(n0@ == "presence"@ && n1@ == "admitted_query"@ && n2@ == "expired_query"@ && n3@ == "candidate_validation"@); // checks recovery_phase_label_rule with recovery_observations_client::each_phase_has_its_own_label in recovery_observations::metric_labels_keep_their_names
}

fn each_stage_has_its_own_label() {
    let n0 = stage_label(Stage::Scanned);
    let n1 = stage_label(Stage::Eligible);
    let n2 = stage_label(Stage::Admitted);
    let n3 = stage_label(Stage::Completed);
    let n4 = stage_label(Stage::Skipped);
    let n5 = stage_label(Stage::Blocked);
    assert(n0@ == "scanned"@ && n1@ == "eligible"@ && n2@ == "admitted"@ && n3@ == "completed"@ && n4@ == "skipped"@ && n5@ == "blocked"@); // checks recovery_stage_label_rule with recovery_observations_client::each_stage_has_its_own_label in recovery_observations::metric_labels_keep_their_names
}

fn each_outcome_has_its_own_label() {
    let n0 = outcome_label(Outcome::Observed);
    let n1 = outcome_label(Outcome::Committed);
    let n2 = outcome_label(Outcome::Replay);
    let n3 = outcome_label(Outcome::Refused);
    let n4 = outcome_label(Outcome::KnownAbort);
    let n5 = outcome_label(Outcome::Unknown);
    assert(n0@ == "observed"@ && n1@ == "committed"@ && n2@ == "replay"@ && n3@ == "refused"@ && n4@ == "known_abort"@ && n5@ == "unknown"@); // checks recovery_outcome_label_rule with recovery_observations_client::each_outcome_has_its_own_label in recovery_observations::metric_labels_keep_their_names
}

}
