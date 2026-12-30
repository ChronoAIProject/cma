verus! {
pub open spec fn lifecycle_submission_outcome_rule(
    original_id: String, phase: String, terminal: Option<(u16, Vec<u8>)>, result: SubmissionOutcome,
) -> bool {
    match result {
        SubmissionOutcome::InFlight { id, status } =>
            terminal.is_none() && (id@, status@) == (original_id@, phase@),
        SubmissionOutcome::Terminal { id, status, body } =>
            terminal.is_some() && id@ == original_id@ && status == terminal.unwrap().0 && body@ == terminal.unwrap().1@,
    }
}

pub open spec fn lifecycle_legacy_status_rule(status: u16, result: &str) -> bool {
    &&& (status < 400 ==> result@ == "ready"@)
    &&& (status >= 400 ==> result@ == "failed"@)
}
}
