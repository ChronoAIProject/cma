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


pub open spec fn permission_read_step_result<E>(
    read: ReadObservation<bool, E>,
    step: PermissionStep,
) -> bool {
    &&& (step is Settled <==> read is Absent || (read matches ReadObservation::Present(open) && !open))
    &&& (step is Confirm <==> (read matches ReadObservation::Present(open) && open))
    &&& (step is Unknown <==> read is Malformed)
}

pub open spec fn prompt_reply_action_result<T, E>(
    read: ReadObservation<T, E>,
    recoverable: bool,
    action: PromptReplyAction,
) -> bool {
    &&& (action is NoFailure <==> read is Absent || read is Present)
    &&& (action is RetainForRecovery <==> read is Malformed && recoverable)
    &&& (action is PublishFailure <==> read is Malformed && !recoverable)
}

} // verus!
