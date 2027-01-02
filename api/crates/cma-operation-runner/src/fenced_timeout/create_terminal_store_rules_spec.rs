verus! {

pub open spec fn create_forward_revision_result(
    operation: &str, parent: &str, phase: OpExecPhase, status: SandboxStatus,
    generation: u64, revision: u64, result: Option<u64>,
) -> bool {
    &&& (result is Some <==> (operation@ == parent@
        && phase is Executing && status is Provisioning && generation == 1
        && revision < u64::MAX))
    &&& (result matches Some(next) ==> next as int == revision as int + 1)
}

pub open spec fn valid_recorded_attempt(earlier: CreatePublicationAttempt) -> bool {
    earlier.fence > 0 && earlier.epoch > 0 && earlier.member@.len() > 0
        && earlier.operation@.len() > 0
}

pub open spec fn within_publication_custody(
    current: CreatePublicationAttempt, earlier: CreatePublicationAttempt,
) -> bool {
    &&& earlier.fence <= current.fence
    &&& (earlier.fence == current.fence ==> (
        earlier.member@ == current.member@ && earlier.epoch <= current.epoch))
}

pub open spec fn create_reservation_recovery_result(
    current: CreatePublicationAttempt, earlier: CreatePublicationAttempt,
    running: Option<bool>, result: CreateReservationRecovery,
) -> bool {
    let inspect = valid_recorded_attempt(earlier) && within_publication_custody(current, earlier);
    let same_operation = earlier.operation@ == current.operation@
        && earlier.deadline_ms == current.deadline_ms;
    &&& (result is Invalid <==> !valid_recorded_attempt(earlier))
    &&& (result is CheckRunning <==> (inspect && running is None))
    &&& (result is Recover <==> (inspect && running == Some(false) && same_operation))
}

pub open spec fn create_slot_release_origin_result(
    resource: &OperationResource, kind: MajorOpKind, phase: OpExecPhase,
    operation: &str, admitted_fence: u64, current_fence: u64,
    result: Option<(&str, u64)>,
) -> bool {
    let release = resource is Sandbox && (kind is ProvisionSandbox || kind is ClaimPreparedSandbox)
        && phase is FencingRollback && operation@.len() > 0
        && 0 < admitted_fence <= current_fence;
    &&& (result is Some <==> release)
    &&& (result matches Some(origin) ==> origin.0@ == operation@ && origin.1 == admitted_fence)
}

}
