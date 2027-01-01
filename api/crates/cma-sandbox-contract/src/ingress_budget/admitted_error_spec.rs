verus! {

pub open spec fn admitted_refusal_rule<E>(
    error: &AdmittedError<E>,
    result: Option<AdmissionRefusal>,
) -> bool {
    match error {
        AdmittedError::Refused(refusal) => result == Some(*refusal),
        _ => result is None,
    }
}

pub open spec fn admitted_owner_rule<'a, E>(
    error: &'a AdmittedError<E>,
    result: Option<&'a E>,
) -> bool {
    match error {
        AdmittedError::Adapter(owner) => result == Some(owner),
        _ => result is None,
    }
}

pub open spec fn admitted_display_rule<E>(
    error: &AdmittedError<E>,
    result: AdmittedErrorDisplay<'_, E>,
) -> bool {
    match error {
        AdmittedError::Refused(refusal) => result == AdmittedErrorDisplay::Refused(*refusal),
        AdmittedError::Unavailable(detail) =>
            result == AdmittedErrorDisplay::Message("runtime unavailable: ", *detail),
        AdmittedError::Unsupported(detail) =>
            result == AdmittedErrorDisplay::Message("runtime capability is not supported: ", *detail),
        AdmittedError::Adapter(owner) => result == AdmittedErrorDisplay::Adapter(owner),
    }
}

}
