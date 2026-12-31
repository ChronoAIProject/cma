verus! {

pub open spec fn setup_context_request_rule<T>(activity: Option<T>, result: &SetupContextRequest<T>) -> bool {
    match result {
        SetupContextRequest::Submit(retained) => activity == Some(*retained),
        SetupContextRequest::Fetch => activity.is_none(),
    }
}

pub open spec fn setup_reply_target_request_rule(
    gateway: &str, reference: &str, credential: &str, result: SetupReplyTargetRequest<'_>,
) -> bool {
    (result.gateway@, result.prefix@, result.reference@, result.suffix@)
        == (gateway@, "/v1/events/"@, reference@, "/reply-target"@)
        && result.credential@ == credential@ && result.body@ == "{}"@
}

pub open spec fn setup_verified_event_fields_rule(
    platform: Option<&str>, occurred_at: Option<&str>, result: Option<(&str, &str)>,
) -> bool {
    match (platform, occurred_at, result) {
        (Some(source), Some(time), Some((returned_source, returned_time))) =>
            (source@, time@) == (returned_source@, returned_time@),
        (_, _, None) => platform is None || occurred_at is None,
        _ => false,
    }
}

}
