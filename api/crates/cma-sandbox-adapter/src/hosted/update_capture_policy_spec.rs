verus! {
pub open spec fn hosted_capture_offer_rule<T>(
    before: Option<T>, incoming: T, after: Option<T>, result: Result<(), T>,
) -> bool {
    match before {
        Some(first) => after == Some(first) && result == Err(incoming),
        None => after == Some(incoming) && result == Ok(()),
    }
}
}
