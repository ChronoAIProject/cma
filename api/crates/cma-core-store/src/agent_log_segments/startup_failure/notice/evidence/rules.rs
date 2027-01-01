//! What a stored sign-in notice proves about the Agent of a claimed startup.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The sign-in notice as its row stores it. A number counts only as a BSON Int64.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredNotice<'a> {
    pub operation: Option<&'a str>,
    pub payload: Option<&'a str>,
    pub prior: Option<i64>,
    pub origin: Option<i64>,
    pub revision: Option<i64>,
    pub position: Option<i64>,
}

/// The startup that a notice must belong to, with the Agent numbers it was claimed at.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NoticeClaim<'a> {
    pub operation: &'a str,
    pub revision: u64,
    pub position: u64,
    pub origin: u64,
}

/// The number of a claim that BSON cannot store.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NoticeNumber {
    Prior(u64),
    Origin(u64),
    Revision(u64),
    Position(u64),
}

/// The numbers that the notice of one claim stores.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NoticeNumbers {
    pub prior: i64,
    pub origin: i64,
    pub revision: i64,
    pub position: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NumbersRefusal {
    TooLarge(NoticeNumber),
    LastRevision,
    LastPosition,
}

/// A notice takes the next revision and the next log position of its claim.
#[cfg_attr(verus_keep_ghost, verus_spec(numbers =>
    ensures startup_notice_numbers_rule(claim, numbers),
))]
pub fn notice_numbers(claim: &NoticeClaim<'_>) -> Result<NoticeNumbers, NumbersRefusal> {
    let largest = i64::MAX as u64;
    if claim.revision > largest {
        return Err(NumbersRefusal::TooLarge(NoticeNumber::Prior(
            claim.revision,
        )));
    }
    if claim.revision == largest {
        return Err(NumbersRefusal::LastRevision);
    }
    if claim.position > largest {
        return Err(NumbersRefusal::TooLarge(NoticeNumber::Position(
            claim.position,
        )));
    }
    if claim.position == largest {
        return Err(NumbersRefusal::LastPosition);
    }
    if claim.origin > largest {
        return Err(NumbersRefusal::TooLarge(NoticeNumber::Origin(claim.origin)));
    }
    Ok(NoticeNumbers {
        prior: claim.revision as i64,
        origin: claim.origin as i64,
        revision: claim.revision as i64 + 1,
        position: claim.position as i64 + 1,
    })
}

/// A row carries the notice of a claim only with all its numbers and the digest of the stored Open request.
#[cfg_attr(verus_keep_ghost, verus_spec(covers =>
    requires crate::rules::answers_one_result(digest),
    ensures startup_notice_covers_rule(row, notice, operation, numbers, digest, covers),
))]
pub fn notice_covers<E>(
    row: (Option<i64>, Option<i64>),
    notice: &StoredNotice<'_>,
    operation: &str,
    numbers: &NoticeNumbers,
    digest: impl FnOnce() -> Result<String, E>,
) -> Result<bool, E> {
    let covered = row.0 == Some(numbers.revision)
        && row.1 == Some(numbers.position)
        && matches!(notice.operation, Some(stored) if stored == operation)
        && notice.prior == Some(numbers.prior)
        && notice.origin == Some(numbers.origin)
        && notice.revision == Some(numbers.revision)
        && notice.position == Some(numbers.position);
    if !covered {
        return Ok(false);
    }
    match digest() {
        Ok(digest) => Ok(matches!(notice.payload, Some(stored) if stored == digest.as_str())),
        Err(error) => Err(error),
    }
}

/// Skills are left out of a comparison only when the claim had none and this startup pinned them.
#[cfg_attr(verus_keep_ghost, verus_spec(pinned =>
    requires crate::rules::answers_one_result(pin),
    ensures startup_pin_rule(claimed, pin, pinned),
))]
pub fn pinned_by_startup<S, E>(
    claimed: Option<&S>,
    pin: impl FnOnce() -> Result<bool, E>,
) -> Result<bool, E> {
    match claimed {
        Some(_) => Ok(false),
        None => pin(),
    }
}

/// A stored Agent is the claimed one as it is, or as it was before the notice of this startup.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires crate::rules::answers_one_result_for(same, stored, claimed), crate::rules::answers_one_result(before_notice),
        forall |earlier: D| #[trigger] before_notice.ensures((), Ok(Some(earlier)))
            ==> crate::rules::answers_one_result_for(same, &earlier, claimed),
    ensures startup_record_rule(stored, claimed, same, before_notice, matches),
))]
pub fn startup_record_matches<D, E, F: Fn(&D, &D) -> bool>(
    stored: &D,
    claimed: &D,
    same: F,
    before_notice: impl FnOnce() -> Result<Option<D>, E>,
) -> Result<bool, E> {
    if same(stored, claimed) {
        return Ok(true);
    }
    match before_notice() {
        Ok(Some(earlier)) => Ok(same(&earlier, claimed)),
        Ok(None) => Ok(false),
        Err(error) => Err(error),
    }
}

/// What a failed readback takes from the notice of its row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NoticeUse {
    /// The notice belongs to another startup or to an earlier revision.
    Unused,
    /// The reservation has no Open request digest.
    NoPayload,
    Conflict,
    LastPosition,
    TooLarge(NoticeNumber),
    /// The Agent of the claim continues at the numbers of the notice.
    Continue {
        revision: u64,
        position: u64,
    },
}

/// A notice of the same startup and prior revision must agree in every other fact.
#[cfg_attr(verus_keep_ghost, verus_spec(used =>
    ensures startup_notice_use_rule(notice, claim, payload, used),
))]
pub fn notice_use(
    notice: &StoredNotice<'_>,
    claim: &NoticeClaim<'_>,
    payload: Option<&str>,
) -> NoticeUse {
    let largest = i64::MAX as u64;
    if !matches!(notice.operation, Some(stored) if stored == claim.operation) {
        return NoticeUse::Unused;
    }
    if claim.revision > largest {
        return NoticeUse::TooLarge(NoticeNumber::Prior(claim.revision));
    }
    if notice.prior != Some(claim.revision as i64) {
        return NoticeUse::Unused;
    }
    let revision = claim.revision + 1;
    if claim.position == u64::MAX {
        return NoticeUse::LastPosition;
    }
    let position = claim.position + 1;
    let Some(payload) = payload else {
        return NoticeUse::NoPayload;
    };
    if !matches!(notice.payload, Some(stored) if stored == payload) {
        return NoticeUse::Conflict;
    }
    if claim.origin > largest {
        return NoticeUse::TooLarge(NoticeNumber::Origin(claim.origin));
    }
    if notice.origin != Some(claim.origin as i64) {
        return NoticeUse::Conflict;
    }
    if revision > largest {
        return NoticeUse::TooLarge(NoticeNumber::Revision(revision));
    }
    if notice.revision != Some(revision as i64) {
        return NoticeUse::Conflict;
    }
    if position > largest {
        return NoticeUse::TooLarge(NoticeNumber::Position(position));
    }
    if notice.position != Some(position as i64) {
        return NoticeUse::Conflict;
    }
    NoticeUse::Continue { revision, position }
}

/// The log position of a notice counts only below the end of the log and with the expected digest.
#[cfg_attr(verus_keep_ghost, verus_spec(position =>
    ensures startup_notice_position_rule(stored, expected, head, last, position),
))]
pub fn notice_position(
    stored: Option<&str>,
    expected: &str,
    head: Option<i64>,
    last: u64,
) -> Option<u64> {
    let Some(stored) = stored else {
        return None;
    };
    match head {
        Some(head) if stored == expected && head > 0 && head as u64 <= last => Some(head as u64),
        _ => None,
    }
}

/// A log row records a notice only as the sign-in request of its Agent, at its position, with its digest.
#[cfg_attr(verus_keep_ghost, verus_spec(recorded =>
    requires crate::rules::answers_one_result(digest),
    ensures startup_notice_recorded_rule(agent, position, sign_in, expected, digest, recorded),
))]
pub fn notice_is_recorded<E>(
    agent: (&str, &str),
    position: (u64, u64),
    sign_in: bool,
    expected: &str,
    digest: impl FnOnce() -> Result<String, E>,
) -> Result<bool, E> {
    if !(agent.0 == agent.1 && position.0 == position.1 && sign_in) {
        return Ok(false);
    }
    match digest() {
        Ok(digest) => Ok(digest.as_str() == expected),
        Err(error) => Err(error),
    }
}
