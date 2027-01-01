verus! {

pub open spec fn permission_step_rule(
    defers: bool,
    open: Option<bool>,
    step: PermissionStep,
) -> bool {
    &&& (step is Settled) == (!defers || open == Some(false))
    &&& (step is Confirm) == (defers && open == Some(true))
}

pub open spec fn attach_permission_rule(
    step: PermissionStep,
    write: PermissionWrite,
    permission: AttachPermission,
) -> bool {
    &&& (permission is Settled) == (step is Settled)
    &&& (permission is Confirmed) == (step is Confirm && write is Acknowledged)
}

pub open spec fn prompt_attempt_rule(permission: AttachPermission, attempt: PromptAttempt) -> bool {
    &&& (attempt is NotWritten) == (permission is Unconfirmed)
    &&& (attempt is Begin) == !(permission is Unconfirmed)
}

pub open spec fn settled_prompt_attempt_rule(
    step: PermissionStep, write: PermissionWrite, attempt: PromptAttempt,
) -> bool {
    (attempt is Begin) <==> (step is Settled || (step is Confirm && write is Acknowledged))
}

pub open spec fn permission_delivery_seconds_rule(extended: bool, seconds: u64) -> bool {
    seconds == if extended { 15u64 } else { 2u64 }
}

} // verus!
