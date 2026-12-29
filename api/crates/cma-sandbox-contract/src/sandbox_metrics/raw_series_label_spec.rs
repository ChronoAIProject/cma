verus! {
pub open spec fn raw_series_label_value(
    key: &str,
    candidate: Option<(&str, &str)>,
    result: Option<&str>,
) -> bool {
    match candidate {
        Some((name, value)) if key@ == name@ =>
            result is Some && (result->Some_0)@ == value@,
        _ => result is None,
    }
}
}
