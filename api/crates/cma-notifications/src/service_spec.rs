verus! {

pub open spec fn encode_admin_audience_result(
    audience: &AdminAudience,
    result: (&str, Option<&str>),
) -> bool {
    match audience {
        AdminAudience::Direct(subject) => result.0@ == "direct"@
            && (match result.1 { Some(recipient) => subject@ == recipient@, None => false }),
        AdminAudience::Broadcast => result.0@ == "broadcast"@ && result.1 is None,
    }
}

pub open spec fn decode_admin_audience_result(
    kind: &str,
    recipient: Option<String>,
    result: Option<AdminAudience>,
) -> bool {
    match result {
        Some(AdminAudience::Direct(subject)) => kind@ == "direct"@
            && (match recipient { Some(expected) => subject@ == expected@, None => false }),
        Some(AdminAudience::Broadcast) => kind@ == "broadcast"@ && recipient is None,
        None => !((kind@ == "direct"@ && recipient is Some)
            || (kind@ == "broadcast"@ && recipient is None)),
    }
}

pub open spec fn admin_target_result(request: &AdminAudience, result: AdminTarget<'_>) -> bool {
    match (request, result) {
        (AdminAudience::Direct(subject), AdminTarget::Direct(actual)) => subject@ == actual@,
        (AdminAudience::Broadcast, AdminTarget::Broadcast) => true,
        _ => false,
    }
}

pub open spec fn admin_audience_result(request: &AdminAudience, cutoff: i64, result: Audience<'_>) -> bool {
    match (request, result) {
        (AdminAudience::Direct(subject), Audience::Direct(actual)) => subject@ == actual@,
        (AdminAudience::Broadcast, Audience::Broadcast(actual)) => cutoff == actual,
        _ => false,
    }
}

pub open spec fn store_failure_result<DriverError>(
    failure: StoreFailure<DriverError>,
    result: SendError,
) -> bool {
    match failure {
        StoreFailure::Domain(error) => result == error,
        StoreFailure::Driver(_) => result == SendError::Unavailable,
    }
}

}
