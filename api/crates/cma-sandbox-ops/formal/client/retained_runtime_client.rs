use cma_sandbox_ops::retained_runtime_rules::*;
use cma_sandbox_ops::rules::{binding_option_eq, RuntimeBindingEvidence};
use vstd::prelude::*;

verus! {

pub fn check_retained_request_plan<'a, S, V, E,
    R: FnOnce() -> Result<(S, bool, V), E>, C: FnOnce() -> bool,
    Q: FnOnce() -> V, H: FnOnce(u64) -> V,
>(
    requested: RuntimeBindingEvidence<'a>, suspended: Option<RuntimeBindingEvidence<'a>>,
    current: Option<RuntimeBindingEvidence<'a>>, credential: Option<u64>, scoped: bool,
    render: R, validate: C, scope_reaches: Q, historical: H,
    missing: E, invalid: E, foreign: E,
)
    requires retained_plan_answers(requested, suspended, current, credential, scoped, render, validate, scope_reaches, historical),
{
    let ghost spec_answer = render;
    let ghost check = validate;
    let ghost scoped_answer = scope_reaches;
    let ghost history = historical;
    let ghost no_generation = missing;
    let ghost bad_credential = invalid;
    let ghost other_binding = foreign;
    let result = retained_request_plan(
        requested, suspended, current, credential, scoped, render, validate, scope_reaches, historical,
        missing, invalid, foreign,
    );
    let ghost exact = if requested.generation is Some && requested.generation.unwrap() > 0 {
        let generation = requested.generation.unwrap();
        exists|rendered: Result<(S, bool, V), E>| #[trigger] spec_answer.ensures((), rendered)
            && match rendered {
                Err(error) => result == Err(error),
                Ok((spec, image, reaches)) => {
                    if binding_option_eq(suspended, Some(requested)) {
                        if credential is Some && credential.unwrap() > 0 {
                            let cutoff = credential.unwrap();
                            exists|valid: bool| #[trigger] check.ensures((), valid)
                                && if valid {
                                    result matches Ok(plan)
                                        && plan_keeps_request(requested, generation, spec, image, plan)
                                        && if scoped { scoped_answer.ensures((), plan.reaches) }
                                            else { history.ensures((cutoff,), plan.reaches) }
                                } else {
                                    result == Err(bad_credential)
                                }
                        } else {
                            result == Err(bad_credential)
                        }
                    } else if binding_option_eq(current, Some(requested)) {
                        result matches Ok(plan) && plan_keeps_request(requested, generation, spec, image, plan)
                            && plan.reaches == reaches
                    } else {
                        result == Err(other_binding)
                    }
                },
            }
    } else {
        result == Err(no_generation)
    };
    assert(exact); // checks retained_request_plan_rule with retained_runtime_client::check_retained_request_plan in retained_custody::retained_request_route_rule
}

proof fn request_has_one_answer<'a, S, V, E,
    R: FnOnce() -> Result<(S, bool, V), E>, C: FnOnce() -> bool,
    Q: FnOnce() -> V, H: FnOnce(u64) -> V,
>(
    requested: RuntimeBindingEvidence<'a>, suspended: Option<RuntimeBindingEvidence<'a>>,
    current: Option<RuntimeBindingEvidence<'a>>, credential: Option<u64>, scoped: bool,
    render: R, validate: C, scope_reaches: Q, historical: H,
    missing: E, invalid: E, foreign: E,
    first: Result<RetainedRuntimePlan<'a, S, V>, E>, second: Result<RetainedRuntimePlan<'a, S, V>, E>,
)
    requires
        retained_plan_answers(requested, suspended, current, credential, scoped, render, validate, scope_reaches, historical),
        retained_request_plan_rule(requested, suspended, current, credential, scoped, render, validate, scope_reaches, historical, missing, invalid, foreign, first),
        retained_request_plan_rule(requested, suspended, current, credential, scoped, render, validate, scope_reaches, historical, missing, invalid, foreign, second),
    ensures first == second,
{
}

}
