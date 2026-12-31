verus! {

pub closed spec fn inbox_subject_value<'a>(subject: InboxSubject<'a>) -> &'a str {
    subject.0
}

pub closed spec fn inbox_credential_class(subject: InboxSubject<'_>) -> CredentialClass {
    subject.1
}


pub open spec fn inbox_subject_value_result(owner: InboxSubject<'_>, result: &str) -> bool {
    result == inbox_subject_value(owner)
}

pub open spec fn inbox_credential_class_result(owner: InboxSubject<'_>, result: CredentialClass) -> bool {
    result == inbox_credential_class(owner)
}

pub open spec fn inbox_subject_result(
    subject: &str, verified_subject: &str, credential: CredentialClass,
    result: Option<InboxSubject<'_>>,
) -> bool {
    if subject@.len() > 0 && subject@ == verified_subject@ {
        result is Some && inbox_subject_value(result->Some_0) == subject
            && inbox_credential_class(result->Some_0) == credential
    } else {
        result is None
    }
}

pub open spec fn inbox_selection_result(
    subject: InboxSubject<'_>, registration: Option<Registration<'_>>, now: i64,
    cursor: Option<(&str, i64)>, result: Option<InboxSelection<'_>>,
) -> bool {
    let broadcast_since = match registration {
        Some(row) if row.subject@ == inbox_subject_value(subject)@ => Some(row.first_seen_at),
        _ => None,
    };
    let valid = match cursor {
        Some((owner, position)) => owner@ == inbox_subject_value(subject)@ && position > 0,
        None => true,
    };
    if valid {
        let before = match cursor { Some((_, position)) => Some(position), None => None };
        result == Some(InboxSelection { subject: inbox_subject_value(subject), broadcast_since, now, before })
    } else {
        result is None
    }
}

pub open spec fn inbox_item_result(
    subject: InboxSubject<'_>, item: InboxItem<'_>, requested: &str,
    registration: Option<Registration<'_>>, now: i64, result: Option<InboxItem<'_>>,
) -> bool {
    if item.position > 0 && item.id@ == requested@
        && crate::rules::visible_result(item.visibility, inbox_subject_value(subject), registration, now, true)
    {
        result == Some(item)
    } else {
        result is None
    }
}

pub open spec fn inbox_read_through_result(
    subject: InboxSubject<'_>, prior: u64, requested: InboxWatermark<'_>, committed: u64,
    result: Option<u64>,
) -> bool {
    if requested.subject@ == inbox_subject_value(subject)@ && requested.position <= committed {
        result == Some(if prior >= requested.position { prior } else { requested.position })
    } else {
        result is None
    }
}

pub open spec fn inbox_unread_result(prior: u64, position: u64, marked: bool, result: bool) -> bool {
    result == (position > prior && !marked)
}

}
