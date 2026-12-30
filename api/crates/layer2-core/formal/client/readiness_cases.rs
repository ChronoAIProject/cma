use layer2_core::sandbox::binding::{
    needs_readiness, retained_readiness, Readiness, ReadinessScope, SandboxEvidence, WorkspaceEvidence,
};
use vstd::prelude::*;

verus! {

pub fn check_readiness_lookup(ready: bool, existing: bool, environment: bool) {
    let decision = needs_readiness(ready, existing, environment);
    let profile = needs_readiness(true, false, true);
    let borrowed = needs_readiness(true, true, true);
    let unready = needs_readiness(false, false, true);
    let missing_environment = needs_readiness(true, false, false);
    assert(decision == (ready && !existing && environment) && profile && !borrowed && !unready
        && !missing_environment); // checks readiness_lookup_rule with check_readiness_lookup in sandbox::binding::service_tests::readiness::paused_and_recovering_binding_resources_keep_their_identity_and_state
}

pub fn check_retained_readiness(
    scope: ReadinessScope, sandbox: Option<SandboxEvidence>, workspace: Option<WorkspaceEvidence>,
) {
    let actual = retained_readiness(scope, sandbox, workspace);
    let pinned = ReadinessScope { sandbox: "sandbox", workspace: "workspace", owner: "owner" };
    let live_sandbox = SandboxEvidence { id: "sandbox", owner: "owner", removing: false };
    let live_workspace = WorkspaceEvidence {
        id: "workspace", owner: "owner", sandbox: "sandbox", removing: false,
    };
    let accepted = retained_readiness(pinned, Some(live_sandbox), Some(live_workspace));
    let absent = retained_readiness(pinned, Some(live_sandbox), None);
    let retiring = SandboxEvidence { removing: true, ..live_sandbox };
    let removed = retained_readiness(pinned, Some(retiring), Some(live_workspace));
    let foreign = WorkspaceEvidence { owner: "another", ..live_workspace };
    let corrupt = retained_readiness(pinned, Some(retiring), Some(foreign));
    let ghost exact = match (sandbox, workspace, actual) {
        (Some(s), Some(w), verdict) => {
            let linked = s.id@ == scope.sandbox@ && w.id@ == scope.workspace@
                && s.owner@ == scope.owner@ && w.owner@ == scope.owner@ && w.sandbox@ == scope.sandbox@;
            match verdict {
                Readiness::Ready => linked && !s.removing && !w.removing,
                Readiness::Unavailable => linked && (s.removing || w.removing),
                Readiness::Corrupt(reason) => !linked
                    && reason@ == "binding backing resource ownership is inconsistent"@,
            }
        }
        (_, _, verdict) => verdict is Unavailable,
    };
    assert(exact && accepted is Ready && absent is Unavailable && removed is Unavailable
        && (corrupt matches Readiness::Corrupt(reason)
            && reason@ == "binding backing resource ownership is inconsistent"@)); // checks retained_readiness_rule with check_retained_readiness in sandbox::binding::service_tests::readiness::backing_resource_owner_mismatch_is_not_absence_or_usable_readiness
}

}
