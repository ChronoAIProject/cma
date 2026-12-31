verus! {

pub open spec fn relay_bind_scope_rule<T>(initial: Option<T>, owner_present: bool, result: Option<T>) -> bool {
    if owner_present { result.is_none() } else { result == initial }
}

pub open spec fn relay_retained_text_rule(observed: Option<&str>, retained: &str, result: bool) -> bool {
    result <==> observed.is_some() && observed.unwrap()@ == retained@
}

pub open spec fn relay_prepare_binding_rule(
    observed_runtime: &str, retained_runtime: &str, same_pod: bool,
    observed_digest: Option<&str>, retained_digest: &str, result: bool,
) -> bool {
    result <==> observed_runtime@ == retained_runtime@ && same_pod
        && observed_digest.is_some() && observed_digest.unwrap()@ == retained_digest@
}

pub open spec fn relay_retry_outcome_rule<T, E, D>(
    observed: Result<T, (E, RelayErrorKind)>,
    unreadable: Option<D>,
    result: Result<(E, D), Result<T, E>>,
) -> bool {
    match observed {
        Ok(value) => result == Err(Ok(value)),
        Err((error, kind)) => if kind is Unavailable && unreadable.is_some() {
            result == Ok((error, unreadable.unwrap()))
        } else {
            result == Err(Err(error))
        },
    }
}

pub open spec fn relay_retry_before_deadline_rule(delay_nanos: u128, remaining_nanos: Option<u128>, result: bool) -> bool {
    result <==> remaining_nanos.is_some() && delay_nanos < remaining_nanos.unwrap()
}

pub open spec fn relay_trace_outcome_rule(
    marker: Option<RelayMarkerKind>, error: Option<RelayErrorKind>, result: RelayTraceOutcome,
) -> bool {
    match marker {
        Some(RelayMarkerKind::Unreadable) => matches!(result, RelayTraceOutcome::Open(text) if text@ == "unreadable"@),
        Some(RelayMarkerKind::Invalid) => matches!(result, RelayTraceOutcome::Open(text) if text@ == "invalid"@),
        _ => match error {
            None => if marker.is_some() { result is MarkerReady } else { result is Silent },
            Some(RelayErrorKind::Rejected) => matches!(result, RelayTraceOutcome::Open(text) if text@ == "rejected"@),
            Some(RelayErrorKind::Capacity) => matches!(result, RelayTraceOutcome::Open(text) if text@ == "capacity"@),
            Some(_) => matches!(result, RelayTraceOutcome::Open(text) if text@ == "unavailable"@),
        },
    }
}

}
