verus! {

pub open spec fn revive_replacement_result(
    kind: MajorOpKind, phase: OpExecPhase, generation: u64,
    source: ReviveFrom<'_>, replacement: ReceiverIdentity<'_>, accepted: bool,
) -> bool {
    let valid_identity = replacement.runtime@.len() > 0 && replacement.boot@.len() > 0
        && replacement.home@.len() > 0;
    let addressable = match source {
        ReviveFrom::Allocation => true,
        ReviveFrom::RetainedRuntime { runtime, boot, home } =>
            (replacement.runtime@, replacement.home@) == (runtime@, home@) && replacement.boot@ != boot@,
        ReviveFrom::AgentSlot => false,
    };
    accepted <==> addressable && valid_identity && generation > 0
        && kind is ReviveSandbox && phase is Executing
}

pub open spec fn handoff_retry_result(
    failure: HandoffFailure, enabled: bool, result: Result<OwnershipError, OwnershipError>,
) -> bool {
    match failure {
        HandoffFailure::ReceiverUnavailable(detail) => result == Ok(OwnershipError::Unavailable(detail)),
        HandoffFailure::Ownership(error) =>
            (result is Ok <==> enabled && error is Unavailable)
                && match result { Ok(retained) | Err(retained) => retained == error },
    }
}

pub open spec fn drain_label_result(cause: DrainCause, result: &str) -> bool {
    let event = (cause, result@);
    event == (DrainCause::PreStop, "prestop"@)
        || event == (DrainCause::Shutdown, "shutdown"@)
        || event == (DrainCause::OwnershipFailure, "ownership_failure"@)
        || event == (DrainCause::HttpFailure, "http_failure"@)
        || event == (DrainCause::StartupStalled, "startup_stalled"@)
}

pub open spec fn drain_publish_result<T>(retained: &Option<T>, proposed: T, publish: Option<T>) -> bool {
    (publish is Some <==> retained is None) && (publish is Some ==> publish->Some_0 == proposed)
}

}
