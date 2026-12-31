use cma_sandbox_ops::worker::prepared_create_rules::*;

verus! {
pub fn check_prepared_adoption_rule(facts: PreparedAdoption<'_>) {
    let ghost original = facts.sandbox;
    let ghost target = facts.target;
    let ghost generation = facts.credential_generation;
    let admitted = prepared_adoption(facts);
    assert(admitted ==> original@ == target@ && generation == Some(1));
    let admitted = prepared_adoption(PreparedAdoption {
        prepared_claim_execution: true, provisioning: true, claimed: true,
        sandbox: "s", target: "s", reservation: "s", home_matches: true,
        installed: Some("digest"), admitted_installation: Some("digest"), credential_generation: Some(1),
    });
    assert(admitted);
    let refused = prepared_adoption(PreparedAdoption {
        prepared_claim_execution: true, provisioning: true, claimed: true,
        sandbox: "s", target: "s", reservation: "other", home_matches: true,
        installed: Some("digest"), admitted_installation: Some("digest"), credential_generation: Some(1),
    });
    assert(!refused); // checks prepared_adoption_rule with check_prepared_adoption_rule in prepared_create::prepared_adoption_rule
}
pub fn check_prepared_create_receipt_rule(facts: PreparedReceipt<'_>) {
    let ghost fence = facts.fence;
    let ghost admitted = facts.expected_fence;
    let ghost branch = facts.branch;
    let ghost retained_branch = facts.expected_branch;
    let receipt = prepared_create_receipt(facts);
    assert(receipt ==> fence == admitted && branch@ == retained_branch@);
    let accepted = prepared_create_receipt(PreparedReceipt {
        fence: 2, expected_fence: 2, operation: "op", expected_operation: "op", agent_matches: true,
        commit: "commit", expected_commit: "commit", worktree: "wt", expected_worktree: "wt",
        branch: "branch", expected_branch: "branch", home: "home", expected_home: "home",
        conversation_matches: true, output_present: true,
    });
    assert(accepted);
    let refused = prepared_create_receipt(PreparedReceipt {
        fence: 2, expected_fence: 2, operation: "op", expected_operation: "op", agent_matches: true,
        commit: "commit", expected_commit: "commit", worktree: "wt", expected_worktree: "wt",
        branch: "other", expected_branch: "branch", home: "home", expected_home: "home",
        conversation_matches: true, output_present: true,
    });
    assert(!refused); // checks prepared_create_receipt_rule with check_prepared_create_receipt_rule in prepared_create::prepared_create_receipt_rule
}
pub fn check_prepared_runtime_rule(facts: PreparedRuntime) {
    let ghost generation = facts.generation;
    let ghost retained = facts.retained_generation;
    let ghost admitted = facts.admitted_generation;
    let result = prepared_runtime(facts);
    assert(result ==> generation == Some(admitted) && retained == generation);
    let result = prepared_runtime(PreparedRuntime {
        workspace_ready: true, generation: Some(7), retained_generation: Some(7), admitted_generation: 7,
        runtime_matches: true, version_matches: true, boot_matches: true,
    });
    assert(result);
    let result = prepared_runtime(PreparedRuntime {
        workspace_ready: true, generation: Some(7), retained_generation: Some(7), admitted_generation: 7,
        runtime_matches: true, version_matches: true, boot_matches: false,
    });
    assert(!result); // checks prepared_runtime_rule with check_prepared_runtime_rule in prepared_create::prepared_runtime_rule
}
pub fn check_prepared_workspace_receipt_rule(facts: PreparedWorkspaceReceipt<'_>) {
    let ghost path = facts.path;
    let ghost source = facts.source_commit;
    let ghost expected = facts.expected;
    let ghost observed = facts.observed;
    let ghost setup_count = facts.setup_count;
    let ghost commit = facts.commit;
    let ghost retained = facts.retained_commit;
    let accepted = prepared_workspace_receipt(facts);
    assert(accepted ==> path@ == "/home/cma/workspace"@ && source.is_none()
        && expected.fence == observed.fence && expected.operation@ == observed.operation@
        && expected.workspace@ == observed.workspace@ && expected.name@ == observed.name@
        && setup_count == 0
        && (commit@.len() == 40 || commit@.len() == 64)
        && (retained.is_none() || retained.unwrap()@ =~= commit@));
    let commit = &[b'A'; 40];
    let other = &[b'a'; 40];
    assert(forall|j: int| 0 <= j < 40 ==> commit@[j] == b'A' && other@[j] == b'a');
    assert(commit@[0] == b'A' && other@[0] == b'a');
    assert(!(commit@ =~= other@));
    let identity = PreparedWorkspaceIdentity { fence: 7, operation: "op", workspace: "w", name: "name" };
    let exact = prepared_workspace_receipt(PreparedWorkspaceReceipt {
        expected: identity, observed: identity,
        path: "/home/cma/workspace", commit, retained_commit: Some(commit),
        source_commit: None, setup_count: 0,
    });
    assert(exact);
    let changed_fence = prepared_workspace_receipt(PreparedWorkspaceReceipt {
        expected: identity, observed: PreparedWorkspaceIdentity { fence: 8, ..identity },
        path: "/home/cma/workspace", commit, retained_commit: Some(commit),
        source_commit: None, setup_count: 0,
    });
    assert(!changed_fence);
    let different = prepared_workspace_receipt(PreparedWorkspaceReceipt {
        expected: identity, observed: identity,
        path: "/home/cma/workspace", commit, retained_commit: Some(other),
        source_commit: None, setup_count: 0,
    });
    assert(!different);
    let malformed = prepared_workspace_receipt(PreparedWorkspaceReceipt {
        expected: identity, observed: identity,
        path: "/home/cma/workspace", commit: b"not-a-commit", retained_commit: None,
        source_commit: None, setup_count: 0,
    });
    assert(!malformed); // checks prepared_workspace_receipt_rule with check_prepared_workspace_receipt_rule in prepared_create::prepared_workspace_receipt_rule
}
pub fn check_prepared_session_authority_rule(operation: &str, origin: u64, write: u64) {
    proof { reveal_strlit("op"); }
    let result = prepared_session_authority(operation, origin, write);
    assert(result ==> operation@.len() > 0 && 0 < origin <= write);
    let result = prepared_session_authority("op", 1, 2);
    assert(result);
    let result = prepared_session_authority("op", 2, 1);
    assert(!result); // checks prepared_session_authority_rule with check_prepared_session_authority_rule in prepared_create::prepared_session_authority_rule
}
pub fn check_prepared_completion_rule(outcome: Result<bool, (bool, bool)>) {
    let schedule = prepared_completion(outcome);
    assert(schedule.action is KeepOriginal ==> outcome == Err((true, true)) && schedule.delay_seconds == 5);
    let schedule = prepared_completion(Ok(true));
    assert(schedule.action is Publish && schedule.delay_seconds == 5);
    let schedule = prepared_completion(Err((false, true)));
    assert(schedule.action is Retire && schedule.delay_seconds == 30); // checks prepared_completion_rule with check_prepared_completion_rule in prepared_create::prepared_completion_rule
    let schedule = prepared_completion(Err((true, true)));
    assert(schedule.action is KeepOriginal && schedule.delay_seconds == 5);
}
pub fn check_prepared_probe_retry_rule(runtime: bool, unavailable: bool, pending: bool) {
    let result = prepared_probe_retry(runtime, unavailable, pending);
    assert(result && !unavailable ==> runtime && pending);
    let result = prepared_probe_retry(true, false, true);
    assert(result);
    let result = prepared_probe_retry(false, false, true);
    assert(!result); // checks prepared_probe_retry_rule with check_prepared_probe_retry_rule in prepared_create::prepared_probe_retry_rule
}
pub fn check_create_failure_rule(stale: bool, exhausted: bool, retryable: bool) {
    let result = create_failure(stale, exhausted, retryable);
    assert(result is Retry ==> !stale && !exhausted && retryable);
    let result = create_failure(false, false, true);
    assert(result is Retry);
    let result = create_failure(false, true, true);
    assert(result is Fatal); // checks create_failure_rule with check_create_failure_rule in prepared_create::create_failure_rule
    let result = create_failure(true, true, true);
    assert(result is CustodyLost);
}
pub fn check_create_retry_millis_rule(attempt: u32) {
    let result = create_retry_millis(attempt);
    assert(250 <= result <= 2_000);
    let result = create_retry_millis(2);
    assert(result == 1_000);
    let result = create_retry_millis(u32::MAX);
    assert(result == 2_000); // checks create_retry_millis_rule with check_create_retry_millis_rule in prepared_create::create_retry_millis_rule
}
pub fn check_prepared_native_observation_rule(handle: bool, observed: &str, sandbox: &str, generation: u64, running: bool) {
    let result = prepared_observation(handle, observed, sandbox, generation, running);
    assert(result ==> handle && generation == 1 && observed@ == sandbox@ && running);
    let result = prepared_observation(true, "s", "s", 1, true);
    assert(result);
    let result = prepared_observation(true, "s", "s", 2, true);
    assert(!result); // checks prepared_native_observation_rule with check_prepared_native_observation_rule in prepared_create::prepared_native_observation_rule
}
pub fn check_prepared_process_ready_rule(credential: bool, installed: bool, installation_ready: bool, observed: usize, expected: usize) {
    let result = prepared_process_ready(true, credential, false, installed, installation_ready, observed, expected);
    assert(result ==> !credential && (!installed || installation_ready) && observed == expected);
    let result = prepared_process_ready(true, false, false, true, true, 1, 1);
    assert(result);
    let result = prepared_process_ready(true, true, false, true, true, 1, 1);
    assert(!result); // checks prepared_process_ready_rule with check_prepared_process_ready_rule in prepared_create::prepared_process_ready_rule
}
pub fn check_prepared_environment_rule(count: usize, first: Option<(&str, &str)>, image: bool) {
    let result = prepared_environment(count, first, image);
    assert(result && count > 0 ==> count == 1 && image && first.is_some());
    let result = prepared_environment(1, Some(("CMA_MACHINE_INCLUDED", "1")), true);
    assert(result);
    let result = prepared_environment(1, Some(("CMA_MACHINE_INCLUDED", "1")), false);
    assert(!result); // checks prepared_environment_rule with check_prepared_environment_rule in prepared_create::prepared_environment_rule
}
}
