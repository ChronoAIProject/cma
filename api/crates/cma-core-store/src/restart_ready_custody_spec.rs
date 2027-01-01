verus! {

pub open spec fn restart_ready_parents_result(
    current: RestartParents, observed: RestartParentRevisions, original_worktree: u64, result: RestartReadyGuards,
) -> bool {
    let same_parents = (current.sandbox_revision, current.workspace_revision, current.worktree_revision)
        == (observed.sandbox, observed.workspace, original_worktree)
        && original_worktree == observed.worktree;
    let settled_sandbox = current.sandbox_status@ == "active"@ && current.credential_delivered
        && !(current.has_checkpoint || current.has_operation);
    let ready_checkout = (current.workspace_status@, current.worktree_status@) == ("ready"@, "ready"@);
    result.parent == (same_parents && settled_sandbox)
        && result.checkout == ready_checkout
}

pub open spec fn retained_runtime_binding_result(
    retained: RetainedRuntime, sandbox: &str, generation: Option<u64>, boot: Option<&str>, qualified: bool,
) -> bool {
    let live = generation matches Some(observed_generation) && boot matches Some(observed_boot)
        && (sandbox@, observed_generation, observed_boot@)
            == (retained.sandbox@, retained.generation, retained.boot@);
    qualified == (live && retained.generation != 0 && retained.boot@.len() > 0)
}

pub open spec fn retained_runtime_home_result(expected: &str, observed: Option<&str>, qualified: bool) -> bool {
    qualified == (observed matches Some(home) && home@ == expected@)
}

#[verifier::prophetic]
pub open spec fn retained_runtime_result<H: FnOnce() -> bool>(
    retained: RetainedRuntime, sandbox: &str, generation: Option<u64>, boot: Option<&str>, home: H, qualified: bool,
) -> bool {
    if retained_runtime_binding_result(retained, sandbox, generation, boot, true) {
        home.ensures((), qualified)
    } else {
        !qualified
    }
}

// The Home is read only behind the binding.
pub open spec fn retained_runtime_bound(
    retained: RetainedRuntime, sandbox: &str, generation: Option<u64>, boot: Option<&str>,
) -> bool {
    retained_runtime_binding_result(retained, sandbox, generation, boot, true)
}

// The comparison of the Home has one answer.
#[verifier::prophetic]
pub open spec fn single_home_answer<H: FnOnce() -> bool>(home: H) -> bool {
    !(home.ensures((), true) && home.ensures((), false))
}

}
