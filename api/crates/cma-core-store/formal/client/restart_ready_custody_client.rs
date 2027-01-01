use cma_core_store::restart_ready_custody::*;
use vstd::prelude::*;

verus! {
    fn parents(current: RestartParents, observed: RestartParentRevisions, original_worktree: u64) {
        let guards = restart_ready_parent_guards(current, observed, original_worktree);
        if guards.parent {
            assert(current.sandbox_revision == observed.sandbox);
            assert(current.workspace_revision == observed.workspace);
            assert(current.sandbox_status@ == "active"@ && current.credential_delivered);
            assert(current.worktree_revision == observed.worktree);
        }
        assert(guards.checkout == (current.workspace_status@ == "ready"@ && current.worktree_status@ == "ready"@));
        let parents = RestartParents {
            sandbox_status: "active", workspace_status: "ready", worktree_status: "ready",
            sandbox_revision: 7, workspace_revision: 11, worktree_revision: 19,
            has_operation: false, has_checkpoint: false, credential_delivered: true,
        };
        let observed = RestartParentRevisions { sandbox: 7, workspace: 11, worktree: 19 };
        let accepted = restart_ready_parent_guards(parents, observed, 19);
        assert(accepted == RestartReadyGuards { parent: true, checkout: true });
        let moved = restart_ready_parent_guards(parents, observed, 18);
        assert(!moved.parent); // checks restart_ready_parents_result with restart_ready_custody_client::parents in restart_ready_custody::restart_ready_requires_the_exact_parent_revisions_and_ready_hierarchy
    }

    fn binding(retained: RetainedRuntime, sandbox: &str, generation: Option<u64>, boot: Option<&str>) {
        if retained_runtime_binding_matches(retained, sandbox, generation, boot) {
            assert(retained.sandbox@ == sandbox@);
            assert(generation == Some(retained.generation));
            assert(boot matches Some(live) && live@ == retained.boot@);
        }
        proof { reveal_strlit("boot-a"); }
        let retained = RetainedRuntime { sandbox: "sandbox-a", generation: 11, boot: "boot-a" };
        let current = retained_runtime_binding_matches(retained, "sandbox-a", Some(11), Some("boot-a"));
        assert(current);
        let legacy = RetainedRuntime { sandbox: "sandbox-a", generation: 0, boot: "boot-a" };
        let unversioned = retained_runtime_binding_matches(legacy, "sandbox-a", Some(0), Some("boot-a"));
        assert(!unversioned); // checks retained_runtime_binding_result with restart_ready_custody_client::binding in restart_ready_custody::retained_runtime_requires_a_versioned_binding_and_the_original_home
    }

    fn home(expected: &str, observed: Option<&str>) {
        let matched = retained_runtime_home_matches(expected, observed);
        if let Some(home) = observed {
            assert(matched == (home@ == expected@));
        }
        let present = retained_runtime_home_matches("home-a", Some("home-a"));
        assert(present);
        let absent = retained_runtime_home_matches("home-a", None);
        assert(!absent); // checks retained_runtime_home_result with restart_ready_custody_client::home in restart_ready_custody::retained_runtime_requires_a_versioned_binding_and_the_original_home
    }

    fn runtime() {
        proof { reveal_strlit("boot-a"); }
        let retained = RetainedRuntime { sandbox: "sandbox-a", generation: 11, boot: "boot-a" };
        let both = retained_runtime_matches(retained, "sandbox-a", Some(11), Some("boot-a"), || -> (r: bool) ensures r { true });
        let home = retained_runtime_matches(retained, "sandbox-a", Some(11), Some("boot-a"), || -> (r: bool) ensures !r { false });
        let binding = retained_runtime_matches(retained, "sandbox-a", Some(12), Some("boot-a"), || -> (r: bool) ensures r { true });
        assert(both && !home && !binding); // checks retained_runtime_result with restart_ready_custody_client::runtime in restart_ready_custody::a_retained_runtime_needs_its_binding_and_then_its_home
    }

    fn a_vague_home_is_no_answer() {
        let retained = RetainedRuntime { sandbox: "sandbox-a", generation: 11, boot: "boot-a" };
        let vague = || -> (r: bool) ensures r || !r { true };
        assert(!single_home_answer(vague));
        let unread = retained_runtime_matches(retained, "sandbox-a", Some(12), Some("boot-a"), vague);
        assert(!unread);
    }

    /// The same runtime with the same Home has one answer.
    proof fn a_retained_runtime_has_one_answer<H: FnOnce() -> bool>(
        retained: RetainedRuntime, sandbox: &str, generation: Option<u64>, boot: Option<&str>, home: H, one: bool, other: bool,
    )
        requires
            retained_runtime_bound(retained, sandbox, generation, boot) ==> single_home_answer(home),
            retained_runtime_result(retained, sandbox, generation, boot, home, one),
            retained_runtime_result(retained, sandbox, generation, boot, home, other),
        ensures
            one == other,
    {
    }
}
