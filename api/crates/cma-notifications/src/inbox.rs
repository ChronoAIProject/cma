//! Authorization and read-state rules for the authenticated inbox.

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
