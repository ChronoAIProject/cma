verus! {

pub open spec fn readiness_lookup_rule(
    ready: bool, existing_agent: bool, profile_environment: bool, result: bool,
) -> bool {
    !result <==> (!ready || existing_agent || !profile_environment)
}

pub open spec fn retained_readiness_rule(
    scope: ReadinessScope, sandbox: Option<SandboxEvidence>, workspace: Option<WorkspaceEvidence>,
    result: Readiness,
) -> bool {
    match (sandbox, workspace) {
        (Some(sandbox), Some(workspace)) => {
            let expected = (scope.sandbox@, scope.owner@, scope.workspace@, scope.owner@, scope.sandbox@);
            let observed = (sandbox.id@, sandbox.owner@, workspace.id@, workspace.owner@, workspace.sandbox@);
            match result {
                Readiness::Ready => expected == observed && !sandbox.removing && !workspace.removing,
                Readiness::Unavailable => expected == observed && (sandbox.removing || workspace.removing),
                Readiness::Corrupt(reason) => expected != observed
                    && reason@ == "binding backing resource ownership is inconsistent"@,
            }
        }
        _ => result is Unavailable,
    }
}

}
