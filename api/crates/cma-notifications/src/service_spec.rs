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

pub open spec fn admin_publication_result<Link>(
    input: AdminPublicationInput<'_, Link>, result: Result<AdminPublication<'_, Link>, SendError>,
) -> bool {
    let item_expiry = input.created_at_millis as int + 2_592_000_000;
    let command_expiry = input.created_at_millis as int + 3_196_800_000;
    match result {
        Ok(plan) => {
            &&& plan.input == input
            &&& plan.item_expires_at_millis as int == item_expiry
            &&& (match plan.command_expires_at_millis {
                Some(expiry) => expiry as int == command_expiry,
                None => command_expiry > i64::MAX,
            })
            &&& (match (input.audience, plan.recipient) {
                (Audience::Direct(subject), Some(recipient)) => recipient@ == subject@,
                (Audience::Broadcast(_), None) => true,
                _ => false,
            })
        },
        Err(error) => item_expiry > i64::MAX && error == SendError::Invalid,
    }
}

pub open spec fn admin_preview_plan_result(
    target: &AdminAudience, now: i64, result: Result<AdminPreviewPlan<'_>, SendError>,
) -> bool {
    let deadline = (now as int + 600) * 1000;
    let allowed = admin_audience_allowed(target) && i64::MIN <= deadline <= i64::MAX;
    match result {
        Ok(plan) => allowed && plan.target == target && plan.cutoff == now
            && admin_audience_result(target, now, plan.audience)
            && plan.expires_at_millis as int == deadline,
        Err(error) => !allowed && error == SendError::Invalid,
    }
}

pub open spec fn admin_preview_publication_result(
    id: String, plan: AdminPreviewPlan<'_>, recipients: u64,
    result: Result<AdminPreviewPublication, SendError>,
) -> bool {
    match result {
        Ok(publication) => {
            let reported = publication.reply.expires_at as int * 1000;
            let expiry = plan.expires_at_millis as int;
            &&& publication.reply.id@ == id@
            &&& publication.reply.recipients == recipients
            &&& publication.stored_recipients as int == recipients as int
            &&& publication.expires_at_millis == plan.expires_at_millis
            &&& reported <= expiry < reported + 1000
        },
        Err(error) => recipients > i64::MAX as u64 && error == SendError::Corrupt,
    }
}

pub open spec fn committed_admin_preview_result(
    reply: AdminPreview, committed: bool, result: Result<AdminPreview, SendError>,
) -> bool {
    match result {
        Ok(confirmed) => committed && confirmed == reply,
        Err(error) => !committed && error == SendError::Unavailable,
    }
}

pub open spec fn committed_presentation_result(
    first_at: i64, committed: bool, result: Result<Option<i64>, SendError>,
) -> bool {
    result == if committed { Ok(Some(first_at)) } else { Err(SendError::Unavailable) }
}

pub open spec fn presentation_item_id_result(id: &str, result: Option<&str>) -> bool {
    match result {
        Some(actual) => id@ != "inbox_sequence"@ && actual@ == id@,
        None => id@ == "inbox_sequence"@,
    }
}

pub open spec fn presentation_completion_result<DriverError>(
    observed: Result<Option<i64>, StoreFailure<DriverError>>, result: PresentationCompletion,
) -> bool {
    match result {
        PresentationCompletion::Commit(at) => observed == Ok(Some(at)),
        PresentationCompletion::Abort(Ok(None)) => observed == Ok(None),
        PresentationCompletion::Abort(Ok(Some(_))) => false,
        PresentationCompletion::Abort(Err(refusal)) => match observed {
            Err(StoreFailure::Domain(reason)) => refusal == reason,
            Err(StoreFailure::Driver(_)) => refusal == SendError::Unavailable,
            Ok(_) => false,
        },
    }
}

pub open spec fn presentation_receipt_result<Row>(
    observed: Option<Row>, write: AdminPresentationWrite<'_>, result: PresentationReceipt<'_, Row>,
) -> bool {
    match result {
        PresentationReceipt::Retain(actual) => observed == Some(actual),
        PresentationReceipt::Claim(actual) => observed is None && actual == write,
    }
}

pub open spec fn presentation_claim_result(matched: u64, result: Result<bool, SendError>) -> bool {
    match result {
        Ok(true) => matched == 1,
        Ok(false) => matched == 0,
        Err(error) => matched > 1 && error == SendError::Corrupt,
    }
}

pub open spec fn retained_presentation_time_result(
    observed: Option<i64>, result: Result<Option<i64>, SendError>,
) -> bool {
    match result {
        Ok(Some(first)) => observed == Some(first),
        Ok(None) => false,
        Err(error) => observed is None && error == SendError::Corrupt,
    }
}

pub open spec fn retained_admin_preview_result(
    administrator: &str, preview_id: &str, requested: AdminTarget<'_>,
    retained: Option<StoredAdminPreview<'_>>, now: i64,
    result: Result<ConfirmedPreview<'_>, SendError>,
) -> bool {
    let row = retained->Some_0;
    let exact_id = retained is Some && row.id@ == preview_id@;
    let matching_target = match (requested, row.target) {
        (AdminTarget::Direct(requested), AdminAudience::Direct(stored)) => requested@ == stored@,
        (AdminTarget::Broadcast, AdminAudience::Broadcast) => true,
        _ => false,
    };
    let corrupt = exact_id && row.recipients < 0;
    let usable = retained is Some && row.recipients >= 0 && matching_target
        && row.administrator@ == administrator@
        && (now as int + 1) * 1000 <= row.expires_at_millis as int;
    let eligible = exact_id && usable;
    match result {
        Ok(preview) => {
            let reported = preview.expires_at as int * 1000;
            &&& eligible
            &&& preview.administrator@ == row.administrator@
            &&& admin_audience_result(row.target, row.cutoff, preview.count.audience)
            &&& preview.count.recipients as int == row.recipients as int
            &&& reported <= (row.expires_at_millis as int) < reported + 1000
        },
        Err(SendError::Corrupt) => corrupt,
        Err(SendError::Reconfirm) => !corrupt && !eligible,
        Err(_) => false,
    }
}

pub open spec fn confirmed_preview_recount_result(
    confirmation: ConfirmedPreview<'_>, result: ConfirmedPreviewRecount<'_>,
) -> bool {
    let audience = confirmation.count.audience;
    &&& crate::rules::same_audience(audience, result.audience)
    &&& match (audience, result.fence_recipient) {
        (Audience::Direct(subject), Some(recipient)) => subject@ == recipient@,
        (Audience::Broadcast(_), None) => true,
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

pub open spec fn notification_write_admission_result<DriverError>(
    standing: Result<RecipientStanding, DriverError>, result: Result<(), StoreFailure<DriverError>>,
) -> bool {
    match result {
        Ok(()) => standing == Ok(RecipientStanding::Clear),
        Err(StoreFailure::Domain(reason)) => standing == Ok(RecipientStanding::Erasing)
            && reason == SendError::Forbidden,
        Err(StoreFailure::Driver(error)) => standing == Err(error),
    }
}

pub open spec fn notification_position_allocation_result(plan: NotificationPositionAllocation) -> bool {
    &&& plan.row_id@ == "inbox_sequence"@
    &&& plan.position_field@ == "position"@
    &&& plan.increment == 1
    &&& plan.upsert
    &&& plan.return_post_image
}

pub open spec fn assigned_position_result(observed: Option<i64>, result: Result<i64, SendError>) -> bool {
    match result {
        Ok(position) => observed == Some(position),
        Err(error) => observed is None && error == SendError::Corrupt,
    }
}

pub open spec fn admin_audience_allowed(audience: &AdminAudience) -> bool {
    match audience {
        AdminAudience::Direct(subject) => 1 <= vstd::utf8::encode_utf8(subject@).len() <= 255,
        AdminAudience::Broadcast => true,
    }
}

pub open spec fn valid_admin_audience_result(audience: &AdminAudience, result: bool) -> bool {
    result == admin_audience_allowed(audience)
}

pub open spec fn valid_admin_message_result(
    audience: &AdminAudience, key: &[u8], text: &str, result: bool,
) -> bool {
    result == (admin_audience_allowed(audience)
        && crate::rules::send_key_result(key@, true)
        && crate::rules::message_text_result(text, true))
}

pub open spec fn admin_send_replay_result(
    actor: &str, key: &str, payload: &str, retained: Option<CommandRecord<'_>>,
    now: i64, result: Result<Option<&str>, SendError>,
) -> bool {
    let record = retained->Some_0;
    let wrong_slot = retained is Some
        && (record.identity.actor@ != actor@ || record.identity.key@ != key@);
    let active_send = retained is Some && record.identity.operation == CommandOperation::Send
        && now < record.expires_at;
    match result {
        Ok(None) => !wrong_slot && !active_send,
        Ok(Some(id)) => !wrong_slot && active_send && record.payload@ == payload@
            && id@ == record.item_id@,
        Err(SendError::Corrupt) => wrong_slot,
        Err(SendError::Conflict) => !wrong_slot && active_send && record.payload@ != payload@,
        Err(_) => false,
    }
}

pub open spec fn send_continuation_result<Item>(
    attempt: usize, observed: SendObservation<Item>, result: SendContinuation<Item>,
) -> bool {
    match result {
        SendContinuation::Complete(id) => match observed {
            SendObservation::Committed(item) => item == id,
            _ => false,
        },
        SendContinuation::Retry(next) => observed is ConfirmedRetry && attempt < 4
            && next as int == attempt as int + 1,
        SendContinuation::Refused(error) => match observed {
            SendObservation::Committed(_) => false,
            SendObservation::ConfirmedRetry => attempt >= 4 && error == SendError::Unavailable,
            SendObservation::DomainRefusal(refusal) => error == refusal,
            SendObservation::UnknownCommit | SendObservation::FailedCommit
            | SendObservation::FailedBody => error == SendError::Unavailable,
        },
    }
}

}
