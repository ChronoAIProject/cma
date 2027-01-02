verus! {

pub open spec fn reserved_request_read_rule<T, E, R>(
    observed: Result<T, E>, refusal: R, result: Result<T, R>,
) -> bool {
    match observed {
        Ok(value) => result == Ok(value),
        Err(_) => result == Err(refusal),
    }
}

pub open spec fn recovery_request_source_rule<T, E>(
    observed: Option<(T, Result<(), E>)>, source: Result<Option<T>, RetainedRequestRefusal>,
) -> bool {
    match observed {
        None => source == Ok(None),
        Some((state, Ok(_))) => source == Ok(Some(state)),
        Some((_, Err(_))) => source == Err(RetainedRequestRefusal::Allocation),
    }
}

pub open spec fn retained_request_diagnostic_rule(refusal: RetainedRequestRefusal, message: &str) -> bool {
    message@ == match refusal {
        RetainedRequestRefusal::Generation => "retained runtime generation is absent"@,
        RetainedRequestRefusal::Credential => "suspended runtime credential scope is absent"@,
        RetainedRequestRefusal::Foreign => "retained runtime binding is not current or suspended"@,
        RetainedRequestRefusal::Reservation => "failed recovery reservation changed"@,
        RetainedRequestRefusal::Allocation => "admitted recovery allocation changed"@,
        RetainedRequestRefusal::Source => "recovery allocation has no exact retained source"@,
    }
}


pub open spec fn reserved_request_route_rule(
    reserved: Option<u64>, legacy: Option<bool>, ceiling: u64, route: ReservedRequestRoute,
) -> bool {
    let use_legacy = legacy matches Some(eligible) && eligible;
    &&& (route is ReadLegacy <==> reserved is None && legacy is None)
    &&& (route is Absent <==> reserved is None && legacy is Some && !use_legacy)
    &&& (route is ReadBinding <==> reserved is Some || use_legacy)
    &&& (route matches ReservedRequestRoute::ReadBinding(generation) ==>
        (reserved == Some(generation) || reserved is None && generation == ceiling))
}

pub open spec fn reserved_request_binding_rule<T>(
    observed: Option<T>, result: Result<T, RetainedRequestRefusal>,
) -> bool {
    &&& (observed matches Some(binding) ==> result == Ok(binding))
    &&& (observed is None ==> result == Err(RetainedRequestRefusal::Reservation))
}

pub open spec fn reserved_recovery_generation_rule(
    current: &[crate::runtime_authority_rules::AuthorityField],
    original: &[crate::runtime_authority_rules::AuthorityField],
    target: Option<&str>, retained: &str, generation: u64,
    result: Result<u64, RetainedRequestRefusal>,
) -> bool {
    let exact = crate::runtime_authority_rules::same_runtime_authority_fields(current, original)
        && (target is None || (target matches Some(image) && image@ == retained@));
    &&& (exact ==> result == Ok(generation))
    &&& (!exact ==> result == Err(RetainedRequestRefusal::Reservation))
}

pub open spec fn validated_recovery_generation_rule(
    source: u64, requested: crate::rules::RuntimeBindingEvidence,
    suspended: Option<crate::rules::RuntimeBindingEvidence>,
    result: Result<u64, RetainedRequestRefusal>,
) -> bool {
    let exact = crate::rules::binding_option_eq(suspended, Some(requested));
    &&& (exact ==> result == Ok(source))
    &&& (!exact ==> result == Err(RetainedRequestRefusal::Source))
}

}
