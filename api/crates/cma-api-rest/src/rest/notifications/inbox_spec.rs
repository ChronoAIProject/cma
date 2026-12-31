verus! {

pub open spec fn request_owner_result(
    subject: &str, binding: bool, evidence: Option<(&str, CredentialClass)>, result: Option<InboxSubject<'_>>,
) -> bool {
    match evidence {
        Some((verified, class)) if !binding && subject@.len() > 0 && subject@ == verified@ =>
            result is Some
            && cma_notifications::inbox::inbox_subject_value(result->Some_0) == subject
            && cma_notifications::inbox::inbox_credential_class(result->Some_0) == class,
        _ => result is None,
    }
}

pub open spec fn mutation_result<T>(
    observed: Result<Option<T>, SendError>, result: Result<(), Option<SendError>>,
) -> bool {
    &&& ((result is Ok) <==> (observed is Ok && observed->Ok_0 is Some))
    &&& ((result == Err(None)) <==> observed == Ok(None))
    &&& (observed is Err ==> result == Err(Some(observed->Err_0)))
}

pub open spec fn inbox_problem_result(error: SendError, result: NotificationProblem) -> bool {
    &&& (error is Forbidden <==> result == (403, "forbidden", "This caller cannot access this inbox.", "forbidden"))
    &&& (error is Invalid <==> result == (400, "invalid-notification", "The notification request is invalid.", "invalid_notification"))
    &&& (!(error is Forbidden) && !(error is Invalid) ==>
        result == (503, "notification-unavailable", "Notifications are temporarily unavailable.", "notification_unavailable"))
}

}
