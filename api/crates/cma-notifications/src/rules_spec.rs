verus! {

pub open spec fn notification_schema_result(schema: NotificationSchema) -> bool {
    &&& schema.items@ == "notifications"@
    &&& schema.commands@ == "notification_commands"@
    &&& schema.expiry.0@ == "expires_at"@
    &&& schema.expiry.1 == 1
    &&& schema.expire_after_seconds == 0
    &&& schema.inbox@[0].0@ == "audience.kind"@
    &&& schema.inbox@[0].1 == 1
    &&& schema.inbox@[1].0@ == "audience.value"@
    &&& schema.inbox@[1].1 == 1
    &&& schema.inbox@[2].0@ == "position"@
    &&& schema.inbox@[2].1 == -1
    &&& schema.sender.0@ == "sender"@
    &&& schema.sender.1 == 1
    &&& schema.actor.0@ == "actor"@
    &&& schema.actor.1 == 1
    &&& schema.recipient.0@ == "recipient"@
    &&& schema.recipient.1 == 1
}

pub open spec fn notification_state_schema_result(schema: NotificationStateSchema) -> bool {
    &&& schema.read_state@ == "notification_user_state"@
    &&& schema.receipts@ == "notification_receipts"@
    &&& schema.receipt_identity@[0].0@ == "recipient"@
    &&& schema.receipt_identity@[1].0@ == "cause"@
    &&& schema.receipt_identity@[2].0@ == "channel"@
    &&& schema.receipt_identity@[3].0@ == "credential_class"@
    &&& schema.receipt_identity@[0].1 == 1
    &&& schema.receipt_identity@[1].1 == 1
    &&& schema.receipt_identity@[2].1 == 1
    &&& schema.receipt_identity@[3].1 == 1
    &&& schema.receipt_identity_unique
    &&& schema.sparse_read_marks@[0].0@ == "subject"@
    &&& schema.sparse_read_marks@[0].1 == 1
    &&& schema.sparse_read_marks@[1].0@ == "position"@
    &&& schema.sparse_read_marks@[1].1 == 1
}

pub open spec fn audience_member(audience: Audience<'_>, subject: &str, registration: Option<Registration<'_>>) -> bool {
    match audience {
        Audience::Direct(recipient) => recipient@ == subject@,
        Audience::Broadcast(cutoff) => registration is Some
            && registration->Some_0.subject@ == subject@
            && registration->Some_0.first_seen_at <= cutoff,
    }
}

pub open spec fn audience_storage_result(audience: Audience<'_>, result: (&str, Audience<'_>)) -> bool {
    &&& same_audience(audience, result.1)
    &&& (audience is Direct ==> result.0@ == "direct"@)
    &&& (audience is Broadcast ==> result.0@ == "broadcast"@)
}

pub open spec fn audience_includes_result(audience: Audience<'_>, subject: &str, registration: Option<Registration<'_>>, result: bool) -> bool {
    result == audience_member(audience, subject, registration)
}

pub open spec fn visible_result(item: Visibility<'_>, subject: &str, registration: Option<Registration<'_>>, now: i64, result: bool) -> bool {
    result == (audience_member(item.audience, subject, registration) && !item.withdrawn && now < item.expires_at)
}

pub open spec fn unread_result(position: u64, read_through: u64, marked: bool, result: bool) -> bool {
    result == !(marked || position <= read_through)
}

pub open spec fn advance_read_through_result(subject: &str, read_through: u64, requested: InboxWatermark<'_>, committed: u64, result: Option<u64>) -> bool {
    if subject@ == requested.subject@ && requested.position <= committed {
        result == Some(if read_through >= requested.position { read_through } else { requested.position })
    } else {
        result is None
    }
}

pub open spec fn presentation_result(
    item: Visibility<'_>, subject: &str, registration: Option<Registration<'_>>, now: i64,
    class: CredentialClass, times: PresentationTimes, result: Presentation,
) -> bool {
    let permitted = audience_member(item.audience, subject, registration) && !item.withdrawn && now < item.expires_at;
    let observed = if class is PersonBrowser { times.browser } else { times.key };
    match result {
        Presentation::Missing => !permitted,
        Presentation::Retain(at) => permitted && observed == Some(at),
        Presentation::Record { class: actual, at } => permitted && observed is None && actual == class && at == now,
    }
}

pub open spec fn retained_item_audience_result(
    kind: &str, subject: Option<&str>, cutoff: Option<i64>, result: Option<Audience<'_>>,
) -> bool {
    let direct = kind@ == "direct"@ && subject is Some && cutoff is None;
    let broadcast = kind@ == "broadcast"@ && cutoff is Some && subject is None;
    match result {
        None => !direct && !broadcast,
        Some(Audience::Direct(actual)) => direct && actual@ == (subject->Some_0)@,
        Some(Audience::Broadcast(actual)) => broadcast && actual == cutoff->Some_0,
    }
}

pub open spec fn presentation_registration_result<Subject>(
    item: Visibility<'_>, subject: &Subject, now_millis: i64, result: Option<&Subject>,
) -> bool {
    let eligible = item.audience is Broadcast && !item.withdrawn && now_millis < item.expires_at;
    &&& (result is Some) == eligible
    &&& (result is Some ==> result->Some_0 == subject)
}

pub open spec fn admin_presentation_write_result(
    item: Visibility<'_>, item_id: &str, requested_id: &str, subject: &str,
    registration: Option<Registration<'_>>, now_millis: i64, class: CredentialClass,
    result: Option<AdminPresentationWrite<'_>>,
) -> bool {
    let visible_item = item_id@ == requested_id@ && !item.withdrawn && now_millis < item.expires_at
        && audience_member(item.audience, subject, registration);
    match result {
        None => !visible_item,
        Some(write) => {
            &&& visible_item
            &&& write.recipient@ == subject@
            &&& write.cause@ == item_id@
            &&& write.channel@ == "in_app"@
            &&& if class is PersonBrowser {
                write.credential_class@ == "person_browser"@
            } else {
                write.credential_class@ == "key"@
            }
            &&& write.first_at_millis == now_millis
            &&& write.expires_at_millis == item.expires_at
            &&& write.fence_field@ == "presentation_fence"@
            &&& !write.fence_withdrawn
            &&& write.receipt_upsert
            &&& write.receipt_return_after
        },
    }
}

pub open spec fn same_audience(first: Audience<'_>, second: Audience<'_>) -> bool {
    match (first, second) {
        (Audience::Direct(subject), Audience::Direct(other)) => subject@ == other@,
        (Audience::Broadcast(cutoff), Audience::Broadcast(other)) => cutoff == other,
        _ => false,
    }
}

pub open spec fn preview_audience_result(
    administrator: &str, target: AdminTarget<'_>, preview: ConfirmedPreview<'_>, now: i64,
    result: Option<Audience<'_>>,
) -> bool {
    let eligible = administrator@ == preview.administrator@ && now < preview.expires_at
        && match (target, preview.count.audience) {
            (AdminTarget::Direct(recipient), Audience::Direct(confirmed)) => recipient@ == confirmed@,
            (AdminTarget::Broadcast, Audience::Broadcast(_)) => true,
            _ => false,
        };
    &&& (result is Some) == eligible
    &&& (result is Some ==> same_audience(result->Some_0, preview.count.audience))
}

pub open spec fn send_capacity_scan_result(
    audience: Audience<'_>, now_millis: i64, result: SendCapacityScan<'_>,
) -> bool {
    &&& result.expires_after_millis == now_millis
    &&& !result.withdrawn
    &&& result.limit == 100
    &&& match audience {
        Audience::Direct(subject) => result.kind@ == "direct"@
            && (match result.recipient { Some(recipient) => recipient@ == subject@, None => false }),
        Audience::Broadcast(_) => result.kind@ == "broadcast"@ && result.recipient is None,
    }
}

pub open spec fn send_capacity_result(retained: u64, result: bool) -> bool {
    result == ((retained as int) + 1 <= 100)
}

pub open spec fn direct_subject_result(subject: &str, result: bool) -> bool {
    result == (1 <= vstd::utf8::encode_utf8(subject@).len() <= 255)
}

pub open spec fn visible_key_prefix(key: Seq<u8>, end: int) -> bool {
    forall |index: int| 0 <= index < end ==> 33 <= #[trigger] key[index] <= 126
}

pub open spec fn send_key_result(key: Seq<u8>, result: bool) -> bool {
    result == (1 <= key.len() <= 128 && visible_key_prefix(key, key.len() as int))
}

pub open spec fn message_nonblank(text: Seq<char>, end: int) -> bool {
    exists |index: int| 0 <= index < end && !(#[trigger] text[index]).is_whitespace()
}

pub open spec fn message_has_nul(text: Seq<char>, end: int) -> bool {
    exists |index: int| 0 <= index < end && #[trigger] text[index] == '\0'
}

pub open spec fn message_scan(text: Seq<char>, remaining: Seq<char>, content: bool, nul: bool) -> bool {
    let end = text.len() - remaining.len();
    &&& 0 <= end <= text.len()
    &&& remaining =~= text.skip(end)
    &&& content == message_nonblank(text, end)
    &&& nul == message_has_nul(text, end)
}

pub open spec fn message_text_result(text: &str, result: bool) -> bool {
    result == (vstd::utf8::encode_utf8(text@).len() <= 2048
        && message_nonblank(text@, text@.len() as int) && !message_has_nul(text@, text@.len() as int))
}

pub open spec fn expiry_millis_result(now: i64, lifetime: i64, result: Option<i64>) -> bool {
    let instant = (now as int + lifetime as int) * 1000;
    &&& (result is Some) == (i64::MIN <= instant <= i64::MAX)
    &&& (result is Some ==> result->Some_0 as int == instant)
}

pub open spec fn preview_key_fields_result(actor: &str, result: (&str, &str)) -> bool {
    result.0@ == "preview"@ && result.1@ == actor@
}

pub open spec fn send_key_fields_result(actor: &str, key: &str, result: (&str, &str, &str)) -> bool {
    result.0@ == "send"@ && result.1@ == actor@ && result.2@ == key@
}

pub open spec fn withdraw_key_fields_result(actor: &str, key: &str, result: (&str, &str, &str)) -> bool {
    result.0@ == "withdraw"@ && result.1@ == actor@ && result.2@ == key@
}

pub open spec fn retained_send_result(
    actor: &str, key: &str, payload: &str, item_id: &str, expires_at_millis: i64, result: CommandRecord<'_>,
) -> bool {
    let boundary = (result.expires_at as int) * 1000;
    &&& result.identity.actor@ == actor@
    &&& result.identity.operation == CommandOperation::Send
    &&& result.identity.key@ == key@
    &&& result.payload@ == payload@
    &&& result.item_id@ == item_id@
    &&& boundary <= (expires_at_millis as int) < boundary + 1000
}

pub open spec fn command_replay_result(
    identity: CommandIdentity<'_>, payload: &str, retained: Option<CommandRecord<'_>>,
    now: i64, result: CommandReplay<'_>,
) -> bool {
    let record = retained->Some_0;
    let same = retained is Some && now < record.expires_at
        && identity.actor@ == record.identity.actor@ && identity.operation == record.identity.operation
        && identity.key@ == record.identity.key@;
    match result {
        CommandReplay::Fresh => !same,
        CommandReplay::Conflict => same && payload@ != record.payload@,
        CommandReplay::Original(item) => same && payload@ == record.payload@ && item@ == record.item_id@,
    }
}

pub open spec fn admin_send_result(
    authorized: bool, administrator: &str, target: AdminTarget<'_>, observed: AudienceCount<'_>,
    preview: Option<ConfirmedPreview<'_>>, now: i64, result: AdminSend<'_>,
) -> bool {
    let requested = match (target, observed.audience) {
        (AdminTarget::Direct(recipient), Audience::Direct(counted)) => recipient@ == counted@,
        (AdminTarget::Broadcast, Audience::Broadcast(_)) => true,
        _ => false,
    };
    let preview_matches = requested && preview is Some && now < preview->Some_0.expires_at
        && administrator@ == preview->Some_0.administrator@
        && same_audience(observed.audience, preview->Some_0.count.audience);
    let confirmed = preview_matches && observed.recipients == preview->Some_0.count.recipients;
    match result {
        AdminSend::Forbidden => !authorized,
        AdminSend::Reconfirm => authorized && !confirmed,
        AdminSend::NoRecipients => authorized && confirmed && observed.recipients == 0,
        AdminSend::Insert { audience } => authorized && confirmed && observed.recipients > 0
            && same_audience(audience, observed.audience),
    }
}

pub open spec fn preview_recount_result(
    confirmed: AudienceCount<'_>, observed: u64, result: AdminSend<'_>,
) -> bool {
    let unchanged = observed == confirmed.recipients;
    match result {
        AdminSend::Forbidden => false,
        AdminSend::Reconfirm => !unchanged,
        AdminSend::NoRecipients => unchanged && observed == 0,
        AdminSend::Insert { audience } => unchanged && observed > 0
            && same_audience(audience, confirmed.audience),
    }
}

pub open spec fn event_delivery_result(event: CommittedEvent<'_>, owner: &str, muted: bool, result: Option<EventDelivery<'_>>) -> bool {
    let present = match event {
        CommittedEvent::AgentTurnFinished { owner_away, .. } => !owner_away,
        CommittedEvent::AgentTurnFailed { owner_away, .. } => !owner_away,
        _ => false,
    };
    &&& (result is None) == (muted || present)
    &&& (result is Some ==> result->Some_0.recipient@ == owner@ && result->Some_0.event == event)
}

pub open spec fn notification_schema_requirement_result(
    manual: bool, automatic: Option<bool>, required: Option<bool>,
) -> bool {
    required == if manual { Some(true) } else { automatic }
}

}
