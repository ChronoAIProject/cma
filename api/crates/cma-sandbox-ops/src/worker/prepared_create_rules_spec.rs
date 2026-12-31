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
    result == (f.expected.fence == f.observed.fence
        && f.expected.operation@ == f.observed.operation@
        && f.expected.workspace@ == f.observed.workspace@
        && f.expected.name@ == f.observed.name@
        && f.path@ == "/home/cma/workspace"@ && super::bootstrap_rules::commit_bytes_valid(f.commit@) && f.source_commit.is_none() && f.setup_count == 0
        && (f.retained_commit.is_none() || f.retained_commit.unwrap()@ =~= f.commit@))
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
pub open spec fn create_failure_rule(stale: bool, exhausted: bool, retryable: bool, result: CreateFailure) -> bool {
    match result {
        CreateFailure::CustodyLost => stale,
        CreateFailure::Fatal => !stale && (exhausted || !retryable),
        CreateFailure::Retry => !stale && !exhausted && retryable,
    }
}
pub open spec fn create_retry_millis_rule(attempt: u32, result: u64) -> bool {
    if attempt == 0 { result == 250 }
    else if attempt == 1 { result == 500 }
    else if attempt == 2 { result == 1_000 }
    else { result == 2_000 }
}
pub open spec fn prepared_native_observation_rule(handle: bool, observed_sandbox: &str, sandbox: &str, generation: u64, running: bool, result: bool) -> bool {
    result == (handle && observed_sandbox@ == sandbox@ && generation == 1 && running)
}
pub open spec fn prepared_process_ready_rule(boot_matches: bool, credential_ready: bool, restore_pending: bool, installed: bool, installation_ready: bool, processes: usize, expected: usize, result: bool) -> bool {
    result == (boot_matches && !credential_ready && !restore_pending && (!installed || installation_ready) && processes == expected)
}
pub open spec fn prepared_environment_rule(count: usize, first: Option<(&str, &str)>, image: bool, result: bool) -> bool {
    result == (count == 0 || (count == 1 && image && first.is_some()
        && first.unwrap().0@ == "CMA_MACHINE_INCLUDED"@ && first.unwrap().1@ == "1"@))
}
}
