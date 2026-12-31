use cma_sandbox_ops::workspace_worker::observation_rules::*;

verus! {

pub fn check_workspace_observation_fallback_rule<T>(reported: Option<T>, fallback: T) {
    let ghost evidence = reported;
    let ghost default = fallback;
    let chosen = workspace_observation_or(reported, fallback);
    assert(evidence.is_some() ==> Some(chosen) == evidence); // checks workspace_observation_fallback_rule with check_workspace_observation_fallback_rule in workspace_observations::rpc_observation_keeps_exact_correlated_fields
    assert(evidence.is_none() ==> chosen == default);
    let present = workspace_observation_or(Some(7_u32), 3);
    assert(present == 7);
    let missing = workspace_observation_or(None, 3_u32);
    assert(missing == 3);
}

pub fn check_workspace_observation_claim_rule(claimed: Option<&str>, workspace: &str) {
    let matched = workspace_observation_claim_matches(claimed, workspace);
    assert(matched ==> claimed.is_some() && claimed.unwrap()@ == workspace@); // checks workspace_observation_claim_rule with check_workspace_observation_claim_rule in workspace_observations::only_the_same_workspace_claim_can_supply_parent_evidence
    let own = workspace_observation_claim_matches(Some("workspace"), "workspace");
    assert(own);
    let absent = workspace_observation_claim_matches(None, "workspace");
    assert(!absent);
    let foreign = workspace_observation_claim_matches(Some("foreign"), "workspace");
    assert(!foreign);
}

pub fn check_workspace_observation_write_rule(enabled: bool, retryable: bool) {
    let action = workspace_observation_write(enabled, retryable);
    assert(action == WorkspaceObservationWrite::TerminalFailure ==> enabled && !retryable); // checks workspace_observation_write_rule with check_workspace_observation_write_rule in workspace_observations::retryable_failure_never_writes_terminal_evidence
    let terminal = workspace_observation_write(true, false);
    assert(terminal == WorkspaceObservationWrite::TerminalFailure);
    let retry = workspace_observation_write(true, true);
    assert(retry == WorkspaceObservationWrite::FirstFailure);
    let off = workspace_observation_write(false, false);
    assert(off == WorkspaceObservationWrite::Disabled);
}

pub fn check_workspace_observation_capture_rule(enabled: bool) {
    let action = workspace_observation_capture(enabled);
    assert(action == WorkspaceObservationCapture::Observe ==> enabled); // checks workspace_observation_capture_rule with check_workspace_observation_capture_rule in workspace_observations::prepare_observation_preserves_the_future_result_with_either_setting
    let on = workspace_observation_capture(true);
    assert(on == WorkspaceObservationCapture::Observe);
    let off = workspace_observation_capture(false);
    assert(off == WorkspaceObservationCapture::PassThrough);
}

}
