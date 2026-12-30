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
    let ghost source = facts.source_present;
    let ghost commit = facts.commit;
    let ghost retained = facts.retained_commit;
    let result = prepared_workspace_receipt(facts);
    assert(result ==> path@ == "/home/cma/workspace"@ && !source
        && (retained.is_none() || retained.unwrap()@ == commit@));
    let result = prepared_workspace_receipt(PreparedWorkspaceReceipt {
        fence_matches: true, operation_matches: true, workspace_matches: true, name_matches: true,
        path: "/home/cma/workspace", commit: "commit", retained_commit: Some("commit"), valid_commit: true,
        source_present: false, setup_present: false,
    });
    assert(result);
    let result = prepared_workspace_receipt(PreparedWorkspaceReceipt {
        fence_matches: true, operation_matches: true, workspace_matches: true, name_matches: true,
        path: "/home/cma/workspace", commit: "commit", retained_commit: Some("other"), valid_commit: true,
        source_present: false, setup_present: false,
    });
    assert(!result); // checks prepared_workspace_receipt_rule with check_prepared_workspace_receipt_rule in prepared_create::prepared_workspace_receipt_rule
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
}
