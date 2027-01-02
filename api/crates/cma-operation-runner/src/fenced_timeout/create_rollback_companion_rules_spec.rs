verus! {

pub open spec fn create_failure_payload_result(cause: RollbackCause, failure: (&str, &str)) -> bool {
    &&& (failure.0@ == "sandbox_create_timeout"@ <==> cause is Deadline)
    &&& (failure.0@ == "sandbox_create_refused"@ <==> cause is EffectRefused)
    &&& (failure.0@ == "terminal_security"@ <==> cause is CreateCredentialExpiry)
    &&& (cause is CreateCredentialExpiry ==> failure.1@ == "The managed Sandbox credential expires within the safety margin"@)
    &&& (!(cause is CreateCredentialExpiry) ==> failure.1@ == "Sandbox creation did not complete"@)
}

pub open spec fn create_failed_write_result(
    observed: Confirmed<()>, kind: MajorOpKind, plan: CreateFailedWrite,
) -> bool {
    &&& (plan is ConfirmReplay <==> observed is Replayed)
    &&& (plan is VerifyHome <==> observed is Applied)
    &&& (plan matches CreateFailedWrite::VerifyHome { fail_cold_workspace } ==>
        fail_cold_workspace == (kind is ProvisionSandbox))
    &&& (plan matches CreateFailedWrite::Return(result) ==> result == observed)
}

pub open spec fn create_failed_child_result<S, E>(
    startup: Option<S>, workspace_failure: Option<E>, plan: CreateFailedChild<S, E>,
) -> bool {
    &&& (plan is Startup <==> startup is Some)
    &&& (plan is None <==> (startup is None && workspace_failure is None))
    &&& (plan matches CreateFailedChild::Startup(original) ==> startup == Some(original))
    &&& (plan matches CreateFailedChild::WorkspaceEvent(original) ==> workspace_failure == Some(original))
}

}
