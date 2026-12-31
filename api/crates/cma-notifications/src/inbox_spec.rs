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

pub open spec fn inbox_snapshot_allowed(
    subject: InboxSubject<'_>, snapshot: InboxSnapshot<'_>, committed: InboxPositions,
) -> bool {
    &&& snapshot.subject@ == inbox_subject_value(subject)@
    &&& snapshot.positions.administrator <= committed.administrator
    &&& snapshot.positions.personal <= committed.personal
}

pub open spec fn inbox_read_all_result(
    subject: InboxSubject<'_>, prior: InboxPositions, snapshot: InboxSnapshot<'_>,
    committed: InboxPositions, result: Option<InboxPositions>,
) -> bool {
    if inbox_snapshot_allowed(subject, snapshot, committed)
        && prior.administrator <= committed.administrator
        && prior.personal <= committed.personal
    {
        result is Some
            && result->Some_0.administrator == if prior.administrator >= snapshot.positions.administrator {
                prior.administrator
            } else { snapshot.positions.administrator }
            && result->Some_0.personal == if prior.personal >= snapshot.positions.personal {
                prior.personal
            } else { snapshot.positions.personal }
    } else {
        result is None
    }
}

pub open spec fn inbox_read_all_write_result(
    subject: InboxSubject<'_>, through: InboxPositions, result: Option<InboxReadAllWrite<'_>>,
) -> bool {
    if through.administrator <= i64::MAX as u64 && through.personal <= i64::MAX as u64 {
        &&& result is Some
        &&& result->Some_0.subject@ == inbox_subject_value(subject)@
        &&& result->Some_0.streams@[0].through_field@ == "read_through"@
        &&& result->Some_0.streams@[0].sparse_field@ == "position"@
        &&& result->Some_0.streams@[0].through as int == through.administrator as int
        &&& result->Some_0.streams@[1].through_field@ == "personal_read_through"@
        &&& result->Some_0.streams@[1].sparse_field@ == "personal_number"@
        &&& result->Some_0.streams@[1].through as int == through.personal as int
    } else {
        result is None
    }
}

pub open spec fn inbox_page_snapshot_result(
    subject: InboxSubject<'_>, committed: InboxPositions, requested: Option<InboxSnapshot<'_>>,
    result: Option<InboxPositions>,
) -> bool {
    match requested {
        None => result == Some(committed),
        Some(snapshot) if inbox_snapshot_allowed(subject, snapshot, committed) =>
            result == Some(snapshot.positions),
        _ => result is None,
    }
}

pub open spec fn personal_allocation_result(
    subject: &str, inserted: bool, result: Option<PersonalAllocation<'_>>,
) -> bool {
    if inserted {
        result is Some
            && result->Some_0.subject == subject
            && result->Some_0.key@ == "personal_allocator"@
            && result->Some_0.field@ == "personal_number"@
            && result->Some_0.increment == 1
    } else {
        result is None
    }
}

pub open spec fn assigned_personal_number_result(
    subject: &str, observed: Option<(&str, i64)>, result: Option<i64>,
) -> bool {
    match observed {
        None => result == Some(1),
        Some((owner, prior)) if owner@ == subject@ && 0 < prior < i64::MAX =>
            result is Some && result->Some_0 as int == prior as int + 1,
        _ => result is None,
    }
}

pub open spec fn notice_commit_order_result<Id>(
    insert: bool, id: Option<Id>, cluster_time: Option<(u32, u32)>,
    result: Option<NoticeCommitOrder<Id>>,
) -> bool {
    if insert && id is Some && cluster_time is Some {
        result is Some && result->Some_0.id == id->Some_0
            && result->Some_0.seconds == cluster_time->Some_0.0
            && result->Some_0.increment == cluster_time->Some_0.1
    } else {
        result is None
    }
}


/// Compare the first field on which the total keys differ.
pub open spec fn inbox_continuation_result(
    row: &NoticeCommitOrder<&[u8]>, cursor: &NoticeCommitOrder<&[u8]>, result: bool,
) -> bool {
    let id_is_lower = cma_types::content_digest::order::lex_less(row.id@, cursor.id@);
    result == (
        row.seconds < cursor.seconds
        || (row.seconds == cursor.seconds && row.increment < cursor.increment)
        || (row.seconds == cursor.seconds && row.increment == cursor.increment && id_is_lower)
    )
}

pub open spec fn observed_inbox_position_result(observed: Option<i64>, result: Option<u64>) -> bool {
    match observed {
        None => result == Some(0),
        Some(value) if value >= 0 => result is Some && result->Some_0 as int == value as int,
        _ => result is None,
    }
}

pub open spec fn inbox_token_length_result(bytes: usize, result: bool) -> bool {
    result == (bytes <= 4096)
}

pub open spec fn inbox_page_token_fields_result<Boundary>(
    snapshot: InboxSnapshot<'_>, before: Boundary, result: PageTokenFields<'_, Boundary>,
) -> bool {
    &&& result.subject@ == snapshot.subject@
    &&& result.administrator == snapshot.positions.administrator
    &&& result.personal == snapshot.positions.personal
    &&& result.before == before
}

pub open spec fn automatic_inbox_id_result(
    encoded_len: usize, supplied: &str, canonical: Option<&str>, result: bool,
) -> bool {
    result == (encoded_len <= 2048 && match canonical {
        Some(id) => id@ == supplied@,
        None => true,
    })
}

pub open spec fn commit_checkpoint_result<Time>(
    unpublished: bool, checkpoint_exists: bool, time: Option<Time>, result: Result<Time, &'static str>,
) -> bool {
    if unpublished && !checkpoint_exists {
        result is Err && result->Err_0@ == "notification commit history has no retained start boundary"@
    } else {
        match time {
            Some(time) => result == Ok(time),
            None => result is Err && result->Err_0@ == "MongoDB did not return a notification start time"@,
        }
    }
}

pub open spec fn commit_stream_start_result<Time, Token>(
    initial: Time, token: Option<Token>, result: CommitStreamStart<Time, Token>,
) -> bool {
    match token {
        Some(token) => result == CommitStreamStart::Resume(token),
        None => result == CommitStreamStart::From(initial),
    }
}

}
