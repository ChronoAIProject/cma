//! Authorization and read-state rules for the authenticated inbox.

use cma_types::content_digest::order::compare;

use crate::rules::{
    advance_read_through, is_unread, visible, CredentialClass, InboxWatermark, Registration,
    Visibility,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inbox_spec.rs");

/// Inbox access admitted from the authenticated caller and its credential evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct InboxSubject<'a>(&'a str, CredentialClass);

impl<'a> InboxSubject<'a> {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbox_subject_value_result(*self, result)))]
    pub fn subject(&self) -> &'a str {
        self.0
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbox_credential_class_result(*self, result)))]
    pub fn class(&self) -> CredentialClass {
        self.1
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbox_subject_result(subject, verified_subject, credential, result)))]
pub fn plan_inbox_subject<'a>(
    subject: &'a str,
    verified_subject: &str,
    credential: CredentialClass,
) -> Option<InboxSubject<'a>> {
    if !subject.is_empty() && subject == verified_subject {
        Some(InboxSubject(subject, credential))
    } else {
        None
    }
}

/// The retained item fields used by the detail and mark-one rules.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Copy, Clone)]
pub struct InboxItem<'a> {
    pub id: &'a str,
    pub position: u64,
    pub visibility: Visibility<'a>,
}

/// The only fields used to query a recipient's committed administrator inbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Copy, Clone)]
pub struct InboxSelection<'a> {
    pub subject: &'a str,
    pub broadcast_since: Option<i64>,
    pub now: i64,
    pub before: Option<i64>,
}

/// A cursor bounds scan position only after the authenticated subject matches.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbox_selection_result(subject, registration, now, cursor, result)))]
pub fn plan_inbox_selection<'a>(
    subject: InboxSubject<'a>,
    registration: Option<Registration<'_>>,
    now: i64,
    cursor: Option<(&str, i64)>,
) -> Option<InboxSelection<'a>> {
    let before = match cursor {
        Some((owner, position)) if owner == subject.0 && position > 0 => Some(position),
        None => None,
        _ => return None,
    };
    let broadcast_since = match registration {
        Some(row) if row.subject == subject.0 => Some(row.first_seen_at),
        _ => None,
    };
    Some(InboxSelection {
        subject: subject.0,
        broadcast_since,
        now,
        before,
    })
}

/// Every detail and mark-one path requires the exact item and current visibility.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbox_item_result(subject, item, requested, registration, now, result)))]
pub fn plan_inbox_item<'a>(
    subject: InboxSubject<'_>,
    item: InboxItem<'a>,
    requested: &str,
    registration: Option<Registration<'_>>,
    now: i64,
) -> Option<InboxItem<'a>> {
    if item.position > 0
        && item.id == requested
        && visible(item.visibility, subject.0, registration, now)
    {
        Some(item)
    } else {
        None
    }
}

/// The retained read-all fence is monotonic and cannot reach a later commit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbox_read_through_result(subject, prior, requested, committed, result)))]
pub fn plan_inbox_read_through(
    subject: InboxSubject<'_>,
    prior: u64,
    requested: InboxWatermark<'_>,
    committed: u64,
) -> Option<u64> {
    advance_read_through(subject.0, prior, requested, committed)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbox_unread_result(prior, position, marked, result)))]
pub fn inbox_unread(prior: u64, position: u64, marked: bool) -> bool {
    is_unread(position, prior, marked)
}

/// Independent committed positions for administrator and automatic notices.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InboxPositions {
    /// The existing administrator sequence includes direct sends and broadcasts.
    pub administrator: u64,
    /// The automatic-notice sequence belongs to one recipient.
    pub personal: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InboxSnapshot<'a> {
    pub subject: &'a str,
    pub positions: InboxPositions,
}

/// Advance both retained read marks only through a valid snapshot for this owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbox_read_all_result(subject, prior, snapshot, committed, result)))]
pub fn plan_inbox_read_all(
    subject: InboxSubject<'_>,
    prior: InboxPositions,
    snapshot: InboxSnapshot<'_>,
    committed: InboxPositions,
) -> Option<InboxPositions> {
    if snapshot.subject != subject.0
        || snapshot.positions.administrator > committed.administrator
        || snapshot.positions.personal > committed.personal
        || prior.administrator > committed.administrator
        || prior.personal > committed.personal
    {
        return None;
    }
    Some(InboxPositions {
        administrator: prior.administrator.max(snapshot.positions.administrator),
        personal: prior.personal.max(snapshot.positions.personal),
    })
}

/// One matched read-state field and its sparse position field.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InboxReadStream {
    pub through_field: &'static str,
    pub sparse_field: &'static str,
    pub through: i64,
}

/// The subject and two streams to write and prune in the same transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InboxReadAllWrite<'a> {
    pub subject: &'a str,
    pub streams: [InboxReadStream; 2],
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbox_read_all_write_result(subject, through, result)))]
pub fn plan_inbox_read_all_write<'a>(
    subject: InboxSubject<'a>,
    through: InboxPositions,
) -> Option<InboxReadAllWrite<'a>> {
    if through.administrator > i64::MAX as u64 || through.personal > i64::MAX as u64 {
        return None;
    }
    Some(InboxReadAllWrite {
        subject: subject.0,
        streams: [
            InboxReadStream {
                through_field: "read_through",
                sparse_field: "position",
                through: through.administrator as i64,
            },
            InboxReadStream {
                through_field: "personal_read_through",
                sparse_field: "personal_number",
                through: through.personal as i64,
            },
        ],
    })
}

/// Keep the original snapshot when a recipient continues paging.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbox_page_snapshot_result(subject, committed, requested, result)))]
pub fn plan_inbox_page_snapshot(
    subject: InboxSubject<'_>,
    committed: InboxPositions,
    requested: Option<InboxSnapshot<'_>>,
) -> Option<InboxPositions> {
    match requested {
        None => Some(committed),
        Some(snapshot)
            if snapshot.subject == subject.0
                && snapshot.positions.administrator <= committed.administrator
                && snapshot.positions.personal <= committed.personal =>
        {
            Some(snapshot.positions)
        }
        _ => None,
    }
}

/// The recipient key and MongoDB fields used for one automatic notice counter.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PersonalAllocation<'a> {
    pub subject: &'a str,
    pub key: &'static str,
    pub field: &'static str,
    pub increment: i64,
}

/// Allocate only for a new cause. An existing notice keeps its original number.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures personal_allocation_result(subject, inserted, result)))]
pub fn plan_personal_allocation(subject: &str, inserted: bool) -> Option<PersonalAllocation<'_>> {
    if inserted {
        Some(PersonalAllocation {
            subject,
            key: "personal_allocator",
            field: "personal_number",
            increment: 1,
        })
    } else {
        None
    }
}

/// The increment's pre-image determines the number written to the new notice.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assigned_personal_number_result(subject, observed, result)))]
pub fn assigned_personal_number(subject: &str, observed: Option<(&str, i64)>) -> Option<i64> {
    match observed {
        None => Some(1),
        Some((owner, prior)) if owner == subject && prior > 0 && prior < i64::MAX => {
            Some(prior + 1)
        }
        _ => None,
    }
}

/// The position in MongoDB's commit order associated with the inserted row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NoticeCommitOrder<Id> {
    pub id: Id,
    pub seconds: u32,
    pub increment: u32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures notice_commit_order_result(insert, id, cluster_time, result)))]
pub fn plan_commit_order<Id>(
    insert: bool,
    id: Option<Id>,
    cluster_time: Option<(u32, u32)>,
) -> Option<NoticeCommitOrder<Id>> {
    match (insert, id, cluster_time) {
        (true, Some(id), Some((seconds, increment))) => Some(NoticeCommitOrder {
            id,
            seconds,
            increment,
        }),
        _ => None,
    }
}


/// A row continues the page only when its full descending sort key is lower.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbox_continuation_result(row, cursor, result)))]
pub fn falls_after(
    row: &NoticeCommitOrder<&[u8]>,
    cursor: &NoticeCommitOrder<&[u8]>,
) -> bool {
    if row.seconds != cursor.seconds {
        return row.seconds < cursor.seconds;
    }
    if row.increment != cursor.increment {
        return row.increment < cursor.increment;
    }
    match compare(row.id, cursor.id) {
        std::cmp::Ordering::Less => true,
        std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => false,
    }
}


#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_inbox_position_result(observed, result)))]
pub fn observed_inbox_position(observed: Option<i64>) -> Option<u64> {
    match observed {
        None => Some(0),
        Some(value) if value >= 0 => Some(value as u64),
        Some(_) => None,
    }
}

/// Check the encoded token's outer length before decoding or verifying it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbox_token_length_result(bytes, result)))]
pub fn inbox_token_length_allowed(bytes: usize) -> bool {
    bytes <= 4096
}


/// Bind the complete page token data before serializing it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PageTokenFields<'a, Boundary> {
    pub subject: &'a str,
    pub administrator: u64,
    pub personal: u64,
    pub before: Boundary,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbox_page_token_fields_result(snapshot, before, result)))]
pub fn plan_page_token_fields<Boundary>(
    snapshot: InboxSnapshot<'_>,
    before: Boundary,
) -> PageTokenFields<'_, Boundary> {
    PageTokenFields {
        subject: snapshot.subject,
        administrator: snapshot.positions.administrator,
        personal: snapshot.positions.personal,
        before,
    }
}

/// Bound the encoded BSON key and preserve the canonical public identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures automatic_inbox_id_result(encoded_len, supplied, canonical, result)))]
pub fn automatic_inbox_id_allowed(
    encoded_len: usize,
    supplied: &str,
    canonical: Option<&str>,
) -> bool {
    encoded_len <= 2048 && match canonical {
        Some(canonical) => supplied == canonical,
        None => true,
    }
}


/// Observe a new change-stream start only if no item needs unavailable history.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures commit_checkpoint_result(unpublished, checkpoint_exists, time, result)))]
pub fn plan_commit_checkpoint<Time>(
    unpublished: bool,
    checkpoint_exists: bool,
    time: Option<Time>,
) -> Result<Time, &'static str> {
    if unpublished && !checkpoint_exists {
        return Err("notification commit history has no retained start boundary");
    }
    match time {
        Some(time) => Ok(time),
        None => Err("MongoDB did not return a notification start time"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CommitStreamStart<Time, Token> {
    From(Time),
    Resume(Token),
}

/// Resume after the exact saved token when present, including after an empty batch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures commit_stream_start_result(initial, token, result)))]
pub fn plan_commit_stream_start<Time, Token>(
    initial: Time,
    token: Option<Token>,
) -> CommitStreamStart<Time, Token> {
    match token {
        Some(token) => CommitStreamStart::Resume(token),
        None => CommitStreamStart::From(initial),
    }
}
