verus! {

pub open spec fn native_assignment_fresh_proof_rule(pool_image: bool, result: bool) -> bool {
    result <==> !pool_image
}

pub open spec fn native_assignment_precedence_rule<P, E>(policy: Option<(P, bool)>, before: E, result: Result<P, E>) -> bool {
    result == match policy { Some((error, false)) => Ok(error), _ => Err(before) }
}

pub open spec fn native_assignment_post_observation_rule(same_pod: bool, same_annotations: bool, same_spec: bool, result: bool) -> bool {
    result <==> same_pod && same_annotations && same_spec
}

pub open spec fn native_assignment_can_deliver_rule(observed_match: Option<bool>, result: bool) -> bool {
    result <==> observed_match.is_none() || observed_match == Some(true)
}

}
