verus! {

pub open spec fn image_update_leg_admitted_rule(
    kind: MajorOpKind, phase: OpExecPhase, leg: ImageUpdateLeg, admitted: bool,
) -> bool {
    admitted <==> kind is UpdateSandboxImage && match leg {
        ImageUpdateLeg::Target => phase is Executing,
        ImageUpdateLeg::Rollback => phase is FencingRollback,
    }
}

pub open spec fn image_update_refusal_rule(fault: ImageUpdateFault, refusal: ImageUpdateRefusal) -> bool {
    match refusal {
        ImageUpdateRefusal::CustodyLost => fault is LostCustody,
        ImageUpdateRefusal::RetryAfterSeconds(seconds) => fault is Unavailable && seconds == 1,
        ImageUpdateRefusal::Fatal => fault is Other,
    }
}

pub open spec fn image_update_confirmation_rule<T>(
    observed: ImageUpdateConfirmation<T>, accepted: Option<T>,
) -> bool {
    match accepted {
        Some(value) =>
            observed == ImageUpdateConfirmation::Applied(value)
                || observed == ImageUpdateConfirmation::Replayed(value),
        None => observed is StaleFence || observed is Superseded,
    }
}

pub open spec fn image_rollback_finality_rule(
    allocation: bool, admitted: ImageRollbackIdentity<'_>, finality: ImageRollbackIdentity<'_>,
    accepted: bool,
) -> bool {
    accepted <==> (allocation, finality.operation_id@, finality.origin_fence, finality.target_generation)
        == (true, admitted.operation_id@, admitted.origin_fence, admitted.target_generation)
}

} // verus!
