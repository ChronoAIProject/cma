verus! {

pub open spec fn ready_probe_retry_rule(
    stage: ReadyProbeStage, error: ReadyProbeErrorKind, retry: bool,
) -> bool {
    retry <==> (error is Unavailable || (error is ClaimWaiting && stage is Runtime))
}

}
