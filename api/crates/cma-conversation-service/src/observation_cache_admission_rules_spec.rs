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

pub open spec fn observation_window_admission_rule(
    bytes: usize,
    limit: usize,
    live: Option<bool>,
    ready: Option<bool>,
    result: ObservationOutputAdmission,
) -> bool {
    match result {
        ObservationOutputAdmission::Skip => bytes > limit || live == Some(false)
            || (live == Some(true) && ready == Some(false)),
        ObservationOutputAdmission::InspectLease => bytes <= limit && live is None,
        ObservationOutputAdmission::InspectStore => bytes <= limit && live == Some(true) && ready is None,
        ObservationOutputAdmission::Encode => false,
        ObservationOutputAdmission::Insert => bytes <= limit && live == Some(true) && ready == Some(true),
    }
}

pub open spec fn observation_memo_admission_rule(
    live: bool,
    ready: Option<bool>,
    bytes: Option<usize>,
    limit: usize,
    result: ObservationOutputAdmission,
) -> bool {
    match result {
        ObservationOutputAdmission::Skip => !live || ready == Some(false)
            || (ready == Some(true) && (bytes matches Some(n) && n > limit)),
        ObservationOutputAdmission::InspectLease => false,
        ObservationOutputAdmission::InspectStore => live && ready is None,
        ObservationOutputAdmission::Encode => live && ready == Some(true) && bytes is None,
        ObservationOutputAdmission::Insert => live && ready == Some(true)
            && (bytes matches Some(n) && n <= limit),
    }
}

}
