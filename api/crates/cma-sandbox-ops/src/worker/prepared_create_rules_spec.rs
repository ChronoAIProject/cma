verus! {
pub open spec fn prepared_adoption_rule(f: PreparedAdoption, result: bool) -> bool {
    result == (f.prepared_claim_execution && f.provisioning && f.claimed && f.target@ == f.sandbox@
        && f.reservation@ == f.sandbox@ && f.home_matches && f.installed.is_some()
        && f.admitted_installation.is_some() && f.installed.unwrap()@ == f.admitted_installation.unwrap()@
        && f.credential_generation == Some(1))
}
pub open spec fn prepared_create_receipt_rule(f: PreparedReceipt, result: bool) -> bool {
    result == (f.fence == f.expected_fence && f.operation@ == f.expected_operation@ && f.agent_matches
        && f.commit@ == f.expected_commit@ && f.worktree@ == f.expected_worktree@ && f.branch@ == f.expected_branch@
        && f.home@ == f.expected_home@ && f.conversation_matches && f.output_present)
}
pub open spec fn prepared_runtime_rule(f: PreparedRuntime, result: bool) -> bool {
    result == (f.workspace_ready && f.generation == Some(f.admitted_generation)
        && f.retained_generation == Some(f.admitted_generation) && f.runtime_matches && f.version_matches && f.boot_matches)
}
pub open spec fn prepared_workspace_receipt_rule(f: PreparedWorkspaceReceipt, result: bool) -> bool {
    result == (f.fence_matches && f.operation_matches && f.workspace_matches && f.name_matches
        && f.path@ == "/home/cma/workspace"@ && f.valid_commit && !f.source_present && !f.setup_present
        && (f.retained_commit.is_none() || f.retained_commit.unwrap()@ == f.commit@))
}
pub open spec fn prepared_session_authority_rule(operation: &str, origin: u64, write: u64, result: bool) -> bool {
    result == (operation@.len() > 0 && 0 < origin <= write)
}
pub open spec fn prepared_completion_rule(outcome: Result<bool, (bool, bool)>, result: CompletionSchedule) -> bool {
    match result.action {
        PreparedCompletion::Publish => (outcome == Ok(true) && result.delay_seconds == 5)
            || (outcome == Ok(false) && result.delay_seconds == 0),
        PreparedCompletion::KeepOriginal => outcome == Err((true, true)) && result.delay_seconds == 5,
        PreparedCompletion::Retire => outcome.is_err() && outcome != Err((true, true)) && result.delay_seconds == 30,
    }
}
pub open spec fn prepared_probe_retry_rule(runtime: bool, unavailable: bool, pending_claim: bool, result: bool) -> bool {
    result == (unavailable || (runtime && pending_claim))
}
}
