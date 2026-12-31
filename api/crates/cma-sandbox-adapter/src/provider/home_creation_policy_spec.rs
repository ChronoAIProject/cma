verus! {

pub open spec fn home_recovered_claim_rule(deleting: bool, allowed: bool) -> bool {
    allowed == !deleting
}

pub open spec fn home_post_dispatch_rule<T>(prepared: Option<T>, dispatch: HomePostDispatch<T>) -> bool {
    match dispatch {
        HomePostDispatch::Prepared(request) => prepared == Some(request),
        HomePostDispatch::Ordinary => prepared is None,
    }
}

pub open spec fn home_claim_route_rule<T>(
    existing: Option<T>, require_ack: bool, route: HomeClaimRoute<T>,
) -> bool {
    match route {
        HomeClaimRoute::Create => existing is None,
        HomeClaimRoute::Recover(claim) => !require_ack && existing == Some(claim),
        HomeClaimRoute::AlreadyPresent => require_ack && existing is Some,
    }
}

pub open spec fn home_post_route_rule<T, E>(
    response: Result<T, E>, require_ack: bool, route: HomePostRoute<T, E>,
) -> bool {
    match route {
        HomePostRoute::Acknowledged(claim) => response == Ok(claim),
        HomePostRoute::CheckForRecovery(error) => !require_ack && response == Err(error),
        HomePostRoute::Rejected(error) => require_ack && response == Err(error),
    }
}

pub open spec fn home_receipt_route_rule<'a>(
    deleting: bool, operation: Option<&'a str>, requested_marker: Option<&str>,
    observed_marker: Option<&str>, version: Option<&'a str>, route: Option<HomeReceiptRoute<'a>>,
) -> bool {
    let same_marker = match (requested_marker, observed_marker) {
        (None, None) => true,
        (Some(written), Some(read)) => written@ == read@,
        _ => false,
    };
    let may_issue = !deleting && operation is Some && same_marker && version is Some;
    let ordinary = !deleting && operation is None;
    match route {
        None => !ordinary && !may_issue,
        Some(HomeReceiptRoute::WithoutReceipt) => ordinary,
        Some(HomeReceiptRoute::WithReceipt { operation: original, version: captured }) =>
            may_issue && operation == Some(original) && version == Some(captured),
    }
}

pub open spec fn home_recovery_result_rule<T, P, R>(
    observed: Result<Option<T>, R>, post_error: P, route: HomeRecovery<T, P, R>,
) -> bool {
    match route {
        HomeRecovery::Existing(claim) => observed == Ok(Some(claim)),
        HomeRecovery::PostFailed(error) => observed == Ok(None) && error == post_error,
        HomeRecovery::ReadFailed(error) => observed == Err(error),
    }
}

}
