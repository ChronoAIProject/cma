verus! {

pub open spec fn receiver_lease_rule(
    protocol_matches: bool,
    start: u64,
    end: u64,
    directed: Option<(bool, u64)>,
) -> LeaseStatus {
    let span = (end as int) - (start as int);
    let wrong_audience = directed is Some && !directed.unwrap().0;
    let outside_window = directed is Some
        && !(start <= directed.unwrap().1 < end);
    if !protocol_matches {
        LeaseStatus::Unsupported
    } else if !(1 <= span <= 3000) {
        LeaseStatus::InvalidIdentity
    } else if wrong_audience {
        LeaseStatus::AudienceMismatch
    } else if outside_window {
        LeaseStatus::Expired
    } else {
        LeaseStatus::Accepted
    }
}

}
