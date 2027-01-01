verus! {
pub open spec fn lifecycle_name_rule(trimmed: bool, bytes: usize, chars: usize, controls: bool, result: bool) -> bool {
    result <==> (trimmed && 0 < bytes <= 80 && chars <= 64 && !controls)
}
pub open spec fn lifecycle_message_rule(nonblank: bool, bytes: usize, bound: usize, result: bool) -> bool {
    result <==> (nonblank && bytes <= bound)
}
pub open spec fn lifecycle_context_rule(task: bool, repository: bool, sandbox: bool, workspace: bool, result: ContextDecision) -> bool {
    let incompatible = task && repository && (sandbox || workspace);
    match result {
        ContextDecision::RepositoryNeedsNew => incompatible,
        ContextDecision::ChooseOne => !incompatible && sandbox && workspace,
        ContextDecision::Allowed => !incompatible && !(sandbox && workspace),
    }
}
pub open spec fn lifecycle_identifier_byte(byte: u8) -> bool {
    crate::lifecycle_admission_rules::image_alphanumeric(byte) || byte == 95 || byte == 45
}
pub open spec fn lifecycle_identifier_rule(id: &[u8], bound: usize, result: bool) -> bool {
    result <==> (0 < id@.len() <= bound && forall|j: int| 0 <= j < id@.len() ==> lifecycle_identifier_byte(id@[j]))
}
pub open spec fn lifecycle_repository_url_rule(facts: RepositoryUrlFacts, result: bool) -> bool {
    result <==> (facts.https && facts.github && facts.no_username && facts.no_password && facts.no_port
        && facts.no_query && facts.no_fragment && facts.segments == 2 && (facts.strict_task ==> facts.valid_task_segments))
}
pub open spec fn lifecycle_repository_ref_rule(bytes: usize, controls: bool, task: bool, checkout_safe: bool, result: bool) -> bool {
    result <==> (0 < bytes <= 255 && !controls && (task ==> checkout_safe))
}
pub open spec fn lifecycle_service_limit_rule(count: usize, result: bool) -> bool {
    result <==> (count <= 64)
}
pub open spec fn lifecycle_service_append_rule(legacy: bool, present: bool, result: bool) -> bool {
    result <==> (legacy || !present)
}
pub open spec fn recorded_lifecycle_agent_rule(
    sandbox: &str,
    workspace: &str,
    lifecycle_origin: Option<&str>,
    expected_sandbox: &str,
    expected_workspace: &str,
    expected_operation: &str,
    result: bool,
) -> bool {
    result <==> (lifecycle_origin.is_some()
        && lifecycle_origin.unwrap()@ == expected_operation@
        && sandbox@ == expected_sandbox@
        && workspace@ == expected_workspace@)
}

pub open spec fn lifecycle_initial_title_rule(
    mode: Option<LifecycleTitleMode>, name: &str, result: Option<&str>,
) -> bool {
    let automatic = mode == Some(LifecycleTitleMode::Automatic);
    &&& (result.is_none() <==> automatic)
    &&& (!automatic ==> result.unwrap()@ == name@)
}

pub open spec fn lifecycle_retained_context_rule(
    workspace: Option<&[u8]>, sandbox: Option<&[u8]>, image: bool, result: bool,
) -> bool {
    result <==> (
        (workspace.is_none() && sandbox.is_none() || !image)
        && (workspace.is_some() ==> lifecycle_identifier_rule(workspace.unwrap(), 256, true))
        && (sandbox.is_some() ==> lifecycle_identifier_rule(sandbox.unwrap(), 256, true))
    )
}
}
