use cma_sandbox_ops::lifecycle_submission_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_lifecycle_submission_outcome_rule(id: String, phase: String, terminal: Option<(u16, Vec<u8>)>) {
    let ghost expected_id = id@;
    let ghost expected_phase = phase@;
    let expected_terminal = terminal.is_some();
    let projected = lifecycle_submission_outcome(id, phase, terminal);
    assert(match projected {
        SubmissionOutcome::InFlight { id, status } => !expected_terminal && (id@, status@) == (expected_id, expected_phase),
        SubmissionOutcome::Terminal { id, .. } => expected_terminal && id@ == expected_id,
    });
    let pending = lifecycle_submission_outcome("original-op".to_string(), "running".to_string(), None);
    assert(match pending { SubmissionOutcome::InFlight { id, status } => id@ == "original-op"@ && status@ == "running"@, _ => false });
    let mut bytes = Vec::new();
    bytes.push(17u8);
    let finalized = lifecycle_submission_outcome("original-op".to_string(), "running".to_string(), Some((422, bytes)));
    assert(match finalized { SubmissionOutcome::Terminal { id, status, body } => id@ == "original-op"@ && status == 422 && body@ == seq![17u8], _ => false }); // checks lifecycle_submission_outcome_rule with lifecycle_submission_client::check_lifecycle_submission_outcome_rule in lifecycle_submission::terminal_replay_preserves_bytes_without_waking_the_scheduler
}

pub fn check_lifecycle_legacy_status_rule(status: u16) {
    let mapped = lifecycle_legacy_status(status);
    assert(status > 400 ==> mapped@ == "failed"@);
    let before = lifecycle_legacy_status(399);
    assert(before@ == "ready"@);
    let edge = lifecycle_legacy_status(400);
    assert(edge@ == "failed"@); // checks lifecycle_legacy_status_rule with lifecycle_submission_client::check_lifecycle_legacy_status_rule in lifecycle_submission::legacy_receipt_changes_label_at_400
}
}
