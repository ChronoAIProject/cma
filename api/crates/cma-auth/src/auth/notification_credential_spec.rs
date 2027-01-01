verus! {

pub open spec fn notification_request_rule(
    method: &str, path: &str, result: Option<NotificationRequest>,
) -> bool {
    let reads = set!["/api/v1/notifications"@, "/api/v1/notifications/{id}"@];
    let put_paths = set!["/api/v1/notifications/{id}/read"@, "/api/v1/notifications/{id}/presentation"@];
    let can_read = method@ == "GET"@ && reads.contains(path@);
    let can_write = method@ == "PUT"@ && put_paths.contains(path@)
        || method@ == "POST"@ && path@ == "/api/v1/notifications/read-all"@;
    match result {
        Some(NotificationRequest::Read) => can_read,
        Some(NotificationRequest::Write) => can_write,
        None => !can_read && !can_write,
    }
}

pub open spec fn notification_credential_plan_rule<Time, Browser>(
    request: NotificationRequest, subject: &str, source: &CredentialSource<Time>,
    binding: bool, forwarded: bool, personal_key: Option<&str>, browser: Option<(&str, &str, &Browser)>,
    origin_allowed: bool, plan: NotificationCredentialPlan<Browser>,
) -> bool {
    let unbound = !binding && !forwarded;
    let key = unbound && source is Independent && personal_key is Some;
    let verified_browser = unbound && source is Retained && browser is Some
        && browser->Some_0.0@ == subject@ && browser->Some_0.1@ == subject@;
    match plan {
        NotificationCredentialPlan::Attach(NotificationCredentialClass::PersonalKey) => key,
        NotificationCredentialPlan::Attach(NotificationCredentialClass::Browser) =>
            verified_browser && request is Read,
        NotificationCredentialPlan::RecheckBrowser(proof) =>
            verified_browser && request is Write && origin_allowed && proof == browser->Some_0.2,
        NotificationCredentialPlan::Refuse =>
            !key && !(verified_browser && (request is Read || origin_allowed)),
    }
}

}
