verus! {

pub open spec fn reopen_action_rule(kind: MajorOpKind, phase: OpExecPhase,
    fences: Option<(u64, u64)>, result: Option<&str>) -> bool {
    if fences is Some && fences->Some_0.0 != fences->Some_0.1 {
        result is None
    } else if kind is ReviveSandbox && phase is Executing {
        result is Some && result->Some_0@ == "revive.restore_reopen_batch"@
    } else if kind is UpdateSandboxImage {
        result is Some && result->Some_0@ == (if phase is Executing {
            "update.target.restore_reopen_batch"@
        } else {
            "update.rollback.restore_reopen_batch"@
        })
    } else {
        result is None
    }
}

pub open spec fn native_reopen_choice_rule(
    expected: Option<(u64, &str)>, runtime_operation: &str, fence: u64,
    application_revision: Option<u64>, active_turn: Option<u64>, result: bool,
) -> bool {
    result == (application_revision is None && active_turn is None && expected is Some
        && expected->Some_0.0 == fence && expected->Some_0.1@ == runtime_operation@)
}

}
