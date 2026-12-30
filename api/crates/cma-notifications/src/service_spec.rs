verus! {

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

}
