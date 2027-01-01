verus! {

pub open spec fn ingress_refusal_capacity_rule(refusal: AdmissionRefusal, result: bool) -> bool {
    result <==> refusal is AtCapacity
}

pub open spec fn ingress_refusal_display_rule(
    refusal: AdmissionRefusal,
    result: (&'static str, &'static str),
) -> bool {
    match refusal {
        AdmissionRefusal::AtCapacity { phase } =>
            result == ("ingress allocation capacity exhausted during ", phase),
        AdmissionRefusal::InvalidPlan { phase } =>
            result == ("ingress allocation plan exceeds its supported bounds during ", phase),
    }
}

pub open spec fn reservation_result_rule<R>(
    reservation: Option<R>, refusal: AdmissionRefusal, result: Result<R, AdmissionRefusal>,
) -> bool {
    match reservation {
        Some(owner) => result == Ok(owner),
        None => result == Err(refusal),
    }
}

pub open spec fn initialized_reservation_rule<T, R>(
    initialized: Result<T, AdmissionRefusal>, reservation: R,
    result: Result<(T, R), AdmissionRefusal>,
) -> bool {
    match initialized {
        Ok(value) => result == Ok((value, reservation)),
        Err(refusal) => result == Err(refusal),
    }
}

pub open spec fn source_result_custody_rule<T, E>(
    source: Result<T, E>, observed: Result<bool, bool>,
    result: Result<Result<T, E>, AdmissionRefusal>,
) -> bool {
    let valid = (source is Ok && observed == Ok(true)) || (source is Err && observed == Err(true));
    if valid {
        result == Ok(source)
    } else {
        result == Err(AdmissionRefusal::InvalidPlan { phase: "source result ownership" })
    }
}

pub open spec fn diagnostic_owner_rule<T>(
    value: T, admitted: bool, refusal: AdmissionRefusal, result: Result<T, AdmissionRefusal>,
) -> bool {
    if admitted { result == Ok(value) } else { result == Err(refusal) }
}

}
