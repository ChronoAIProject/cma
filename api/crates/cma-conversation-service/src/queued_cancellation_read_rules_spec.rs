verus! {

pub open spec fn queued_cancellation_caller_rule(
    principal_valid: bool,
    actor: &ResourceActor,
    allowed: bool,
) -> bool {
    allowed <==> principal_valid && cma_types::resource_access::ordinary_subject_spec(actor) is Some
}

}
