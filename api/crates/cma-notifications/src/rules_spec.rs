verus! {

pub open spec fn audience_member(audience: Audience<'_>, subject: &str, registration: Option<Registration<'_>>) -> bool {
    match audience {
        Audience::Direct(recipient) => recipient@ == subject@,
        Audience::Broadcast(cutoff) => registration is Some
            && registration->Some_0.subject@ == subject@
            && registration->Some_0.first_seen_at <= cutoff,
    }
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

pub open spec fn same_audience(first: Audience<'_>, second: Audience<'_>) -> bool {
    match (first, second) {
        (Audience::Direct(subject), Audience::Direct(other)) => subject@ == other@,
        (Audience::Broadcast(cutoff), Audience::Broadcast(other)) => cutoff == other,
        _ => false,
    }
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

pub open spec fn event_delivery_result(event: CommittedEvent<'_>, owner: &str, muted: bool, result: Option<EventDelivery<'_>>) -> bool {
    let present = match event {
        CommittedEvent::AgentTurnFinished { owner_away, .. } => !owner_away,
        CommittedEvent::AgentTurnFailed { owner_away, .. } => !owner_away,
        _ => false,
    };
    &&& (result is None) == (muted || present)
    &&& (result is Some ==> result->Some_0.recipient@ == owner@ && result->Some_0.event == event)
}

}
