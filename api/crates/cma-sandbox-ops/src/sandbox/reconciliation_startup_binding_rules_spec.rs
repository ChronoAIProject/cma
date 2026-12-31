verus! {

pub open spec fn startup_binding_route_rule(
    status: SandboxStatus,
    has_runtime: bool,
    operation: Option<MajorOpKind>,
    route: BindingRoute,
) -> bool {
    let resume = status is Reviving && !has_runtime;
    let admit = status is Paused;
    let retire = status is Failed || status is Retiring || status is Retired || !has_runtime;
    let image = status is Rotating && operation is Some && operation.unwrap() is UpdateSandboxImage;
    match route {
        BindingRoute::ResumeRevive => resume,
        BindingRoute::AdmitRevive => admit,
        BindingRoute::RetireHold => !resume && !admit && retire,
        BindingRoute::KeepImageHold => has_runtime && image,
        BindingRoute::Inspect => !resume && !admit && !retire && !image,
    }
}

pub open spec fn startup_inspection_generation_rule(
    recorded: Option<u64>, requested: u64, matches: bool,
) -> bool {
    matches <==> (recorded == Some(requested) && 0 < requested)
}

pub open spec fn startup_inspection_matches_rule(
    expected: StartupInspectionIdentity<'_>,
    observed: StartupInspectionIdentity<'_>,
    running: bool,
    matches: bool,
) -> bool {
    matches <==> (running && expected.0@ == observed.0@ && expected.1@ == observed.1@
        && expected.2 == observed.2 && expected.3@ == observed.3@)
}

pub open spec fn startup_observed_lease_matches_rule(
    recorded: Option<&ActiveOpLease>,
    observed: Option<&ActiveOpLease>,
    matches: bool,
) -> bool {
    matches <==> (match (recorded, observed) {
        (Some(recorded), Some(observed)) => lease_facts(recorded) == lease_facts(observed),
        (None, None) => true,
        _ => false,
    })
}

pub open spec fn startup_publication_effect_rule(
    publication: Publication, effect: BindingPublication,
) -> bool {
    match publication {
        Publication::Published => effect is WakeAndSettle,
        Publication::AlreadyObserved => effect is Settle,
        Publication::Superseded | Publication::StaleFence => effect is Conflict,
    }
}

pub open spec fn startup_native_refusal_rule(
    original: u64, read: NativeBindingRead, route: NativeRefusal,
) -> bool {
    let newer = match read {
        NativeBindingRead::Present(revision) => revision > original,
        _ => false,
    };
    match route {
        NativeRefusal::Conflict => read is Quarantined,
        NativeRefusal::CompareRetainedBinding => newer,
        NativeRefusal::KeepProviderRefusal => !(read is Quarantined) && !newer,
    }
}

pub open spec fn startup_inspection_effect_rule(
    inspection: BindingInspection, failure: Option<StartupFailure>, effect: InspectionEffect,
) -> bool {
    let unavailable = inspection is Unavailable;
    let provider_unavailable = failure is Some && failure.unwrap() is Unavailable;
    match effect {
        InspectionEffect::Proceed => inspection is WithStatus,
        InspectionEffect::Raced => inspection is Missing || inspection is Conflict,
        InspectionEffect::Refused => inspection is WithoutStatus
            || (unavailable && failure is Some && !provider_unavailable),
        InspectionEffect::Unavailable => unavailable && provider_unavailable,
        InspectionEffect::Propagate => inspection is OtherError || (unavailable && failure is None),
    }
}

pub open spec fn startup_conflict_step_rule(
    current: bool, from_publication: bool, step: BindingStep,
) -> bool {
    match step {
        BindingStep::RevisionConflict { from_publication: observed } => {
            current && observed == from_publication
        }
        BindingStep::AuthorityLost => !current,
        BindingStep::Settled => false,
    }
}

}
