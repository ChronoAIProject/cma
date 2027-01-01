verus! {

pub open spec fn image_rollback_target_rule<T>(
    observed: Option<T>, result: Result<T, ImageUpdateRefusal>,
) -> bool {
    &&& (result matches Ok(target) ==> observed == Some(target))
    &&& (observed is None <==> result == Err(ImageUpdateRefusal::CustodyLost))
    &&& (result is Err ==> observed is None)
}

pub open spec fn image_rollback_quiescence_rule<E>(
    observed: Result<(), E>, result: Result<(), ImageUpdateRefusal>,
) -> bool {
    &&& (result is Ok <==> observed is Ok)
    &&& (observed is Err ==> result == Err(ImageUpdateRefusal::RetryAfterSeconds(1)))
}

pub open spec fn image_target_readback_rule(
    admitted: ImageTargetReadback<'_>,
    observed: ImageTargetReadback<'_>,
    matches: bool,
) -> bool {
    matches <==> (admitted.request_id@, admitted.operation_id@, admitted.origin_fence,
        admitted.image@, admitted.generation)
        == (observed.request_id@, observed.operation_id@, observed.origin_fence,
            observed.image@, observed.generation)
        && crate::rules::projected_binding_eq(admitted.original, observed.original)
}

pub open spec fn image_parked_probe_rule<'a, Predecessor>(
    primary: Option<&Predecessor>,
    parked: Option<ImageProbeBinding<'a>>,
    result: Option<ImageProbeBinding<'a>>,
) -> bool {
    &&& (result is Some <==> primary is None && parked is Some)
    &&& (result is Some ==> result == parked)
}

pub open spec fn image_update_leg_admitted_rule(
    kind: MajorOpKind, phase: OpExecPhase, leg: ImageUpdateLeg, admitted: bool,
) -> bool {
    admitted <==> kind is UpdateSandboxImage && match leg {
        ImageUpdateLeg::Target => phase is Executing,
        ImageUpdateLeg::Rollback => phase is FencingRollback,
    }
}

pub open spec fn image_boot_leg_rule(
    kind: MajorOpKind, phase: OpExecPhase, leg: Option<ImageUpdateLeg>,
) -> bool {
    match leg {
        Some(ImageUpdateLeg::Target) => kind is UpdateSandboxImage && phase is Executing,
        Some(ImageUpdateLeg::Rollback) => kind is UpdateSandboxImage && phase is FencingRollback,
        None => !(kind is UpdateSandboxImage),
    }
}

pub open spec fn image_update_refusal_rule(fault: ImageUpdateFault, refusal: ImageUpdateRefusal) -> bool {
    match refusal {
        ImageUpdateRefusal::CustodyLost => fault is LostCustody,
        ImageUpdateRefusal::RetryAfterSeconds(seconds) => fault is Unavailable && seconds == 1,
        ImageUpdateRefusal::Fatal => fault is Other,
    }
}

pub open spec fn nonexecuting_suspend_refusal_rule(stale_fence: bool, refusal: ImageUpdateRefusal) -> bool {
    match refusal {
        ImageUpdateRefusal::CustodyLost => stale_fence,
        ImageUpdateRefusal::RetryAfterSeconds(delay) => !stale_fence && delay == 1,
        ImageUpdateRefusal::Fatal => false,
    }
}

pub open spec fn image_suspend_replay_verification_rule<P>(
    permit: Option<&P>, route: ImageSuspendReplayVerification,
) -> bool {
    (route is VerifyStopped) <==> permit.is_some()
}

pub open spec fn image_suspend_replay_rule<E>(observed: Option<Result<(), E>>, confirmed: bool) -> bool {
    confirmed <==> (observed.is_some() && observed.unwrap() is Ok)
}

pub open spec fn image_permit_preparation_rule<T, P, E>(
    observed: ImagePermitObservation<T, E>, prior: Option<P>,
    result: Result<ImagePermitPreparation<T, P>, E>,
) -> bool {
    match result {
        Ok(ImagePermitPreparation::Prepared(transition, retained)) =>
            observed == ImagePermitObservation::Prepared(transition) && retained == prior,
        Ok(ImagePermitPreparation::Replay(permit)) =>
            observed is SpecDrift && prior == Some(permit),
        Err(error) =>
            observed == ImagePermitObservation::Refused(error)
                || (observed == ImagePermitObservation::SpecDrift(error) && prior.is_none()),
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

pub open spec fn image_anchor_reservation_rule<Leg>(
    read: Option<Leg>, result: AnchorReservation<Leg>,
) -> bool {
    match read {
        Some(leg) => result == AnchorReservation::Existing(leg),
        None => result == AnchorReservation::StopSource,
    }
}

pub open spec fn image_rollback_stopped_source_rule<T, Permit>(
    observed: ImageStoppedSource<Permit>, original: T, target: T, selection: (T, Option<Permit>),
) -> bool {
    match observed {
        ImageStoppedSource::Original(closed) => selection == (original, closed),
        ImageStoppedSource::Target(closed) => selection == (target, Some(closed)),
    }
}

pub open spec fn image_anchor_source_rule<T>(
    suspended_generation: u64, original: (u64, T), target: T, source: T,
) -> bool {
    (suspended_generation == original.0 ==> source == original.1)
        && (suspended_generation != original.0 ==> source == target)
}

pub open spec fn launch_permit_facts(permit: ImageLaunchPermit) -> (
    Seq<char>, u64, Seq<char>, Seq<char>, Seq<char>, bool,
    Option<(Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, u64, bool)>,
) {
    let predecessor = match permit.predecessor {
        Some(source) => Some((source.uid@, source.revision@, source.digest@, source.home@,
            source.image@, source.generation, source.journal_recovery)),
        None => None,
    };
    (permit.runtime@, permit.generation, permit.uid@, permit.revision@, permit.operation@,
        permit.resume, predecessor)
}

pub open spec fn image_launch_permit_rule(
    admitted: Option<ImageLaunchPermit>, read: ImageLaunchPermitRead, matched: bool,
) -> bool {
    let observed = match read {
        ImageLaunchPermitRead::Live(observed) | ImageLaunchPermitRead::Replay(observed) => observed,
    };
    let no_replay = read is Replay && observed.is_none();
    let exact = admitted.is_some() && observed.is_some()
        && launch_permit_facts(admitted.unwrap()) == launch_permit_facts(observed.unwrap());
    &&& matched ==> no_replay || exact
    &&& no_replay || exact ==> matched
}

pub open spec fn image_resume_scope_rule(
    generation: u64, image: Option<&str>, home: Option<&str>,
    observed_generation: u64, observed_image: &str, observed_home: &str, reuse_evidence: bool,
) -> bool {
    reuse_evidence <==> generation == observed_generation && match (image, home) {
        (Some(image), Some(home)) => (image@, home@) == (observed_image@, observed_home@),
        _ => false,
    }
}

pub open spec fn image_resume_transition_rule(
    uid: &str, revision: &str, observed_uid: &str, observed_revision: &str, matches: bool,
) -> bool {
    matches <==> (uid@, revision@) == (observed_uid@, observed_revision@)
}

pub open spec fn image_unlaunched_source_rule(
    phase: OpExecPhase, target: ImageProbeBinding<'_>, original_image: &str,
    rollback: Option<ImageStoppedRollback>, source: Option<ImageUnlaunchedSource<'_>>,
) -> bool {
    match source {
        None => phase is Executing && rollback.is_some(),
        Some(plan) => match rollback {
            None => plan.primary_override.is_none() && plan.parked_fallback.is_none(),
            Some(leg) => phase is FencingRollback
                && match plan.primary_override {
                    Some(selected) => selected == target && leg.suspended_generation == target.generation,
                    None => leg.suspended_generation != target.generation,
                }
                && match plan.parked_fallback {
                    Some(parked) => (parked.image@, parked.generation) == (original_image@, leg.parked_generation),
                    None => false,
                },
        },
    }
}

} // verus!
