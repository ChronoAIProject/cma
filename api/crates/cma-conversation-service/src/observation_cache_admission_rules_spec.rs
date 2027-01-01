verus! {

pub open spec fn observation_readiness_rule(
    first: bool,
    second: Option<bool>,
    result: ObservationReadiness,
) -> bool {
    match result {
        ObservationReadiness::Refused => !first || second == Some(false),
        ObservationReadiness::InspectSecond => first && second is None,
        ObservationReadiness::Available => first && second == Some(true),
    }
}

pub open spec fn observation_page_admission_rule(
    bytes: usize,
    limit: usize,
    entries: usize,
    live: Option<bool>,
    ready: Option<bool>,
    result: SourcePageAdmission,
) -> bool {
    let bounded = bytes <= limit && entries <= 201;
    match result {
        SourcePageAdmission::Skip => !bounded || live == Some(false)
            || (live == Some(true) && ready == Some(false)),
        SourcePageAdmission::InspectLease => bounded && live is None,
        SourcePageAdmission::InspectStore => bounded && live == Some(true) && ready is None,
        SourcePageAdmission::Insert => bounded && live == Some(true) && ready == Some(true),
    }
}

}
