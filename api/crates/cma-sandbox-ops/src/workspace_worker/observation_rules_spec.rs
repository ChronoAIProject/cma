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

pub open spec fn workspace_observation_authority_eligible(
    evidence: (Option<&str>, bool), workspace: &str,
) -> bool {
    evidence.1 && evidence.0.is_some() && evidence.0.unwrap()@ == workspace@
}

pub open spec fn first_workspace_observation_parent_rule(
    authorities: &[(Option<&str>, bool)], workspace: &str, result: Option<usize>,
) -> bool {
    match result {
        None => forall|i: int| 0 <= i < authorities@.len()
            ==> !workspace_observation_authority_eligible(#[trigger] authorities@[i], workspace),
        Some(index) => index < authorities@.len()
            && workspace_observation_authority_eligible(authorities@[index as int], workspace)
            && (forall|i: int| 0 <= i < index
                ==> !workspace_observation_authority_eligible(#[trigger] authorities@[i], workspace)),
    }
}
}
