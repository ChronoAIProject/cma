verus! {
pub open spec fn startup_receiver_candidate_rule(
    operation: Option<(bool, OpExecPhase, MajorOpKind)>,
    eligible: bool,
) -> bool {
    eligible == exists |kind: MajorOpKind|
        operation == Some((true, OpExecPhase::Executing, kind))
        && (kind is ProvisionSandbox || kind is ClaimPreparedSandbox || kind is ReviveSandbox)
}
}
