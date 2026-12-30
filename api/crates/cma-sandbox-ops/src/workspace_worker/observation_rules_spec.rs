verus! {

pub open spec fn workspace_observation_fallback_rule<T>(reported: Option<T>, fallback: T, result: T) -> bool {
    Some(result) == reported || (reported.is_none() && result == fallback)
}

pub open spec fn workspace_observation_claim_rule(claimed: Option<&str>, workspace: &str, result: bool) -> bool {
    result == (claimed.is_some() && claimed.unwrap()@ == workspace@)
}

pub open spec fn workspace_observation_write_rule(
    enabled: bool, retryable: bool, result: WorkspaceObservationWrite,
) -> bool {
    ((result == WorkspaceObservationWrite::Disabled) <==> !enabled)
        && ((result == WorkspaceObservationWrite::FirstFailure) <==> (enabled && retryable))
        && ((result == WorkspaceObservationWrite::TerminalFailure) <==> (enabled && !retryable))
}

pub open spec fn workspace_observation_capture_rule(enabled: bool, result: WorkspaceObservationCapture) -> bool {
    enabled == (result == WorkspaceObservationCapture::Observe)
}

}
