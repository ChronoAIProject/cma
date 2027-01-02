use crate::rules::{binding_option_eq, RetainedBindingSource};

verus! {

#[verifier::prophetic]
pub open spec fn retained_read<A, F: FnOnce() -> A>(read: F) -> bool {
    &&& read.requires(())
    &&& exists|answer: A| #[trigger] read.ensures((), answer)
    &&& forall|one: A, two: A|
        #[trigger] read.ensures((), one) && #[trigger] read.ensures((), two) ==> one == two
}

#[verifier::prophetic]
pub open spec fn historical_at<A, F: FnOnce(u64) -> A>(read: F, cutoff: u64) -> bool {
    &&& read.requires((cutoff,))
    &&& exists|answer: A| #[trigger] read.ensures((cutoff,), answer)
    &&& forall|one: A, two: A|
        #[trigger] read.ensures((cutoff,), one) && #[trigger] read.ensures((cutoff,), two) ==> one == two
}

pub open spec fn selected_binding(
    requested: RuntimeBindingEvidence, suspended: Option<RuntimeBindingEvidence>,
    current: Option<RuntimeBindingEvidence>,
) -> RetainedBindingSource {
    if binding_option_eq(suspended, Some(requested)) {
        RetainedBindingSource::Suspended
    } else if binding_option_eq(current, Some(requested)) {
        RetainedBindingSource::Current
    } else {
        RetainedBindingSource::Refused
    }
}

#[verifier::prophetic]
pub open spec fn retained_plan_answers<'a, S, V, E,
    R: FnOnce() -> Result<(S, bool, V), E>, C: FnOnce() -> bool,
    Q: FnOnce() -> V, H: FnOnce(u64) -> V,
>(
    requested: RuntimeBindingEvidence<'a>, suspended: Option<RuntimeBindingEvidence<'a>>,
    current: Option<RuntimeBindingEvidence<'a>>, credential: Option<u64>, scoped: bool,
    render: R, validate: C, scope_reaches: Q, historical: H,
) -> bool {
    requested.generation is Some && requested.generation.unwrap() > 0 ==> {
        &&& retained_read(render)
        &&& forall|rendered: Result<(S, bool, V), E>| #[trigger] render.ensures((), rendered)
            && rendered is Ok && selected_binding(requested, suspended, current) is Suspended
            && credential is Some && credential.unwrap() > 0 ==> {
                let cutoff = credential.unwrap();
                &&& retained_read(validate)
                &&& forall|valid: bool| #[trigger] validate.ensures((), valid) && valid ==> {
                    if scoped { retained_read(scope_reaches) } else { historical_at(historical, cutoff) }
                }
            }
    }
}

pub open spec fn plan_keeps_request<'a, S, V>(
    requested: RuntimeBindingEvidence<'a>, generation: u64, spec: S,
    rendered_image: bool, plan: RetainedRuntimePlan<'a, S, V>,
) -> bool {
    &&& plan.generation == generation
    &&& plan.handle == requested.handle
    &&& plan.expected_image == requested.version
    &&& plan.image == if rendered_image { Some(requested.version) } else { None }
    &&& plan.spec == spec
}

#[verifier::prophetic]
pub open spec fn retained_request_plan_rule<'a, S, V, E,
    R: FnOnce() -> Result<(S, bool, V), E>, C: FnOnce() -> bool,
    Q: FnOnce() -> V, H: FnOnce(u64) -> V,
>(
    requested: RuntimeBindingEvidence<'a>, suspended: Option<RuntimeBindingEvidence<'a>>,
    current: Option<RuntimeBindingEvidence<'a>>, credential: Option<u64>, scoped: bool,
    render: R, validate: C, scope_reaches: Q, historical: H,
    missing: E, invalid: E, foreign: E, result: Result<RetainedRuntimePlan<'a, S, V>, E>,
) -> bool {
    match requested.generation {
        Some(generation) if generation > 0 =>
            exists|rendered: Result<(S, bool, V), E>| #[trigger] render.ensures((), rendered)
                && match rendered {
                    Err(error) => result == Err(error),
                    Ok((spec, image, reaches)) => match selected_binding(requested, suspended, current) {
                        RetainedBindingSource::Refused => result == Err(foreign),
                        RetainedBindingSource::Current => result matches Ok(plan)
                            && plan_keeps_request(requested, generation, spec, image, plan)
                            && plan.reaches == reaches,
                        RetainedBindingSource::Suspended => match credential {
                            Some(cutoff) if cutoff > 0 =>
                                exists|valid: bool| #[trigger] validate.ensures((), valid)
                                    && if valid {
                                        result matches Ok(plan)
                                            && plan_keeps_request(requested, generation, spec, image, plan)
                                            && if scoped {
                                                scope_reaches.ensures((), plan.reaches)
                                            } else {
                                                historical.ensures((cutoff,), plan.reaches)
                                            }
                                    } else {
                                        result == Err(invalid)
                                    },
                            _ => result == Err(invalid),
                        },
                    },
                },
        _ => result == Err(missing),
    }
}

}
