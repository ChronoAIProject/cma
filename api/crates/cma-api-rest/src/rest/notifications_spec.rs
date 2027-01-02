verus! {

pub open spec fn notification_failure_result(error: SendError, result: NotificationProblem) -> bool {
    let expected: NotificationProblem = match error {
        SendError::Forbidden => (
            403,
            "forbidden",
            "This caller cannot send notifications to this audience.",
            "forbidden",
        ),
        SendError::Invalid => (
            400,
            "invalid-notification",
            "The notification request is invalid.",
            "invalid_notification",
        ),
        SendError::Reconfirm => (
            409,
            "notification-preview-changed",
            "Preview the audience again before sending.",
            "notification_preview_changed",
        ),
        SendError::NoRecipients => (
            409,
            "notification-no-recipients",
            "No registered users match this audience.",
            "notification_no_recipients",
        ),
        SendError::Conflict => (
            409,
            "idempotency-key-reused",
            "This request key was used for a different notification.",
            "idempotency_key_reused",
        ),
        SendError::Capacity => (
            429,
            "notification-capacity",
            "This audience has reached its notification limit.",
            "notification_capacity",
        ),
        SendError::Unavailable | SendError::Corrupt => (
            503,
            "notification-unavailable",
            "Notifications are temporarily unavailable.",
            "notification_unavailable",
        ),
    };
    &&& result.0 == expected.0
    &&& result.1@ == expected.1@
    &&& result.2@ == expected.2@
    &&& result.3@ == expected.3@
}

pub open spec fn withdrawal_response_result<Id>(
    observed: Result<Option<Id>, SendError>, result: WithdrawalResponse<Id>,
) -> bool {
    match result {
        WithdrawalResponse::Item(id) => observed == Ok(Some(id)),
        WithdrawalResponse::Problem(problem) => match observed {
            Ok(None) => problem.0 == 404 && problem.1@ == "notification-not-found"@
                && problem.2@ == "The notification was not found."@
                && problem.3@ == "notification_not_found"@,
            Err(SendError::Forbidden) => problem.0 == 403 && problem.1@ == "forbidden"@
                && problem.2@ == "This caller cannot withdraw notifications."@
                && problem.3@ == "forbidden"@,
            Err(error) => notification_failure_result(error, problem),
            Ok(Some(_)) => false,
        },
    }
}

pub open spec fn notification_timestamp_result(observed: Option<u128>, result: Result<i64, SendError>) -> bool {
    match result {
        Ok(at) => observed is Some && observed->Some_0 as int == at as int,
        Err(SendError::Unavailable) => observed is None || observed->Some_0 > i64::MAX as u128,
        _ => false,
    }
}

pub open spec fn notification_audience_result(value: AudienceBody, result: AdminAudience) -> bool {
    match (value, result) {
        (AudienceBody::Direct(subject), AdminAudience::Direct(actual)) => subject@ == actual@,
        (AudienceBody::Broadcast, AdminAudience::Broadcast) => true,
        _ => false,
    }
}

pub open spec fn notification_link_result(value: LinkBody, result: NotificationLink) -> bool {
    match (value, result) {
        (LinkBody::Sandbox(id), NotificationLink::Sandbox(actual)) => id@ == actual.0@,
        (LinkBody::Agent(id), NotificationLink::Agent(actual)) => id@ == actual.0@,
        (LinkBody::PlatformSettings, NotificationLink::PlatformSettings) => true,
        _ => false,
    }
}

}
