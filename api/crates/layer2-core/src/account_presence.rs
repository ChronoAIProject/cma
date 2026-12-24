//! Whether a person can still sign in, as the source of identities says,
//! and its notices that someone no longer can.
//!
//! Neither is a record of this service's own. A notice says what was true
//! at one moment. Nothing here remembers that a person was disabled: the
//! source does not say when they are let back in, so such a record could
//! never be cleared. What the source does say of a person who is back is
//! when they were last disabled, and that is kept only beside something
//! they authorized, to tell whether it was authorized before or after.
use crate::SubjectId;
use async_trait::async_trait;
use std::time::{Duration, UNIX_EPOCH};

/// The most people one question may name.
pub const MAX_PRESENCE_SUBJECTS: usize = 100;

/// How far the source's clock and a request already under way may run past
/// the moment a notice names. What a person authorized up to this long
/// after that moment is taken to have been authorized before it.
pub const NOTICE_GRACE_SECONDS: u64 = 300;

/// The source gave no answer that can be relied on. Nothing follows from
/// that: not that the person can sign in, and not that they cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("account presence is unknown")]
pub struct AccountPresenceUnknown;

/// What the source says of one person when it is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountAnswer {
    /// Whether the person can sign in.
    pub present: bool,
    /// When their account was last disabled, in milliseconds since the Unix
    /// epoch. The source names it only for a person who can sign in again
    /// after having been disabled. A source that names none says nothing
    /// by that: an earlier version of it may not have known the time.
    pub last_disabled_ms: Option<i64>,
}

impl AccountAnswer {
    /// Can sign in, and no time of an earlier disabling was named.
    pub const PRESENT: Self = Self {
        present: true,
        last_disabled_ms: None,
    };
    pub const ABSENT: Self = Self {
        present: false,
        last_disabled_ms: None,
    };

    /// Can sign in again after having been disabled at `last_disabled_ms`.
    pub const fn back_since(last_disabled_ms: i64) -> Self {
        Self {
            present: true,
            last_disabled_ms: Some(last_disabled_ms),
        }
    }
}

#[async_trait]
pub trait AccountPresence: Send + Sync {
    /// What the source says of each of `subjects` now, in their order.
    /// Every one of them is answered or none is. At most
    /// `MAX_PRESENCE_SUBJECTS` may be named.
    async fn present(
        &self,
        subjects: &[SubjectId],
    ) -> Result<Vec<AccountAnswer>, AccountPresenceUnknown>;
}

/// A source nobody can be asked through. Every question goes unanswered,
/// so nothing that waits for an answer goes ahead.
pub struct UnaskedAccounts;

#[async_trait]
impl AccountPresence for UnaskedAccounts {
    async fn present(&self, _: &[SubjectId]) -> Result<Vec<AccountAnswer>, AccountPresenceUnknown> {
        Err(AccountPresenceUnknown)
    }
}

/// The source's word that a person stopped being able to sign in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountDisableNotice {
    /// The source's own id for this notice. A notice is recorded once.
    pub notice_id: String,
    pub subject: SubjectId,
    /// When it happened by the source's clock, in the model's time format.
    pub disabled_at: String,
}

/// A recorded notice that is due to be acted on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueAccountNotice {
    pub notice: AccountDisableNotice,
    /// When it was recorded, by the store's clock.
    pub received_at: String,
}

impl DueAccountNotice {
    /// Up to when what the person authorized falls under this notice.
    /// A notice dated more than the grace ahead of its arrival is taken
    /// to have happened when it arrived, so it cannot reach into what is
    /// authorized later. `None` when a stamp cannot be read.
    pub fn covers_until(&self) -> Option<String> {
        let disabled = crate::seconds_from_rfc3339(&self.notice.disabled_at)?;
        let received = crate::seconds_from_rfc3339(&self.received_at)?;
        let happened = if disabled > received.saturating_add(NOTICE_GRACE_SECONDS) {
            received
        } else {
            disabled
        };
        let until = happened.checked_add(NOTICE_GRACE_SECONDS)?;
        Some(crate::rfc3339_at(UNIX_EPOCH + Duration::from_secs(until)))
    }
}

/// The answer is unknown and nothing may be assumed from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("account notices are unavailable")]
pub struct AccountNoticesUnavailable;

#[async_trait]
pub trait AccountNoticeStore: Send + Sync {
    /// Records the notice unless one with its id is recorded already, and
    /// returns only once it is durable. `true` when this call recorded it.
    async fn record(
        &self,
        notice: &AccountDisableNotice,
    ) -> Result<bool, AccountNoticesUnavailable>;
    /// Notices due by the store's clock, the longest due first. A new
    /// notice is due at once.
    async fn due(&self, limit: usize) -> Result<Vec<DueAccountNotice>, AccountNoticesUnavailable>;
    /// Makes the notice due again at `until`, in the model's time format.
    async fn put_off(&self, notice_id: &str, until: &str) -> Result<(), AccountNoticesUnavailable>;
    /// Marks the notice dealt with and forgets whom it named.
    async fn finish(&self, notice_id: &str) -> Result<(), AccountNoticesUnavailable>;
}

/// One delivery from the source, exactly as it arrived.
#[derive(Debug, Clone, Copy)]
pub struct AccountNoticeDelivery<'a> {
    /// Request headers by lower-case name, repeated ones repeated.
    pub headers: &'a [(String, String)],
    pub body: &'a [u8],
}

impl<'a> AccountNoticeDelivery<'a> {
    /// The header `name`, if it was sent exactly once.
    pub fn header(&self, name: &str) -> Option<&'a str> {
        let mut sent = self.headers.iter().filter(|(key, _)| key == name);
        let (_, value) = sent.next()?;
        sent.next().is_none().then_some(value.as_str())
    }
}

/// What became of a delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountNoticeOutcome {
    /// Recorded, recorded before, or nothing this service acts on. The
    /// source need not send it again.
    Accepted,
    /// Not shown to come from the source.
    Unauthentic,
    /// From the source, but not something that can be read.
    Malformed,
    /// Could not be recorded. The source should send it again.
    Unavailable,
}

#[async_trait]
pub trait AccountNoticeIntake: Send + Sync {
    /// Judges one delivery. A notice is durable before `Accepted` is given.
    async fn deliver(&self, delivery: AccountNoticeDelivery<'_>) -> AccountNoticeOutcome;
}

#[cfg(any(test, feature = "test-support"))]
pub use memory::{InMemoryAccountNoticeStore, KnownAccounts, StoredNotice};

#[cfg(any(test, feature = "test-support"))]
mod memory {
    use super::*;
    use std::sync::Mutex;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct StoredNotice {
        pub notice_id: String,
        /// Forgotten once the notice is finished.
        pub subject: Option<SubjectId>,
        pub disabled_at: String,
        pub received_at: String,
        pub due_at: String,
        pub finished: bool,
    }

    /// Notices in the order they were recorded, with a clock tests can set.
    #[derive(Default)]
    pub struct InMemoryAccountNoticeStore {
        rows: Mutex<Vec<StoredNotice>>,
        clock: Mutex<Option<String>>,
        failing: Mutex<bool>,
    }

    impl InMemoryAccountNoticeStore {
        /// Fixes the clock at `now`. Unset, it follows the system clock.
        pub fn set_now(&self, now: &str) {
            *self.clock.lock().unwrap() = Some(now.to_owned());
        }

        /// While set, every call fails as an unreachable store would.
        pub fn fail(&self, failing: bool) {
            *self.failing.lock().unwrap() = failing;
        }

        /// Every notice as it stands.
        pub fn rows(&self) -> Vec<StoredNotice> {
            self.rows.lock().unwrap().clone()
        }

        fn clock(&self) -> Result<String, AccountNoticesUnavailable> {
            if *self.failing.lock().map_err(|_| AccountNoticesUnavailable)? {
                return Err(AccountNoticesUnavailable);
            }
            let clock = self.clock.lock().map_err(|_| AccountNoticesUnavailable)?;
            Ok(clock.clone().unwrap_or_else(crate::now_rfc3339))
        }

        fn change(
            &self,
            notice_id: &str,
            change: impl FnOnce(&mut StoredNotice),
        ) -> Result<(), AccountNoticesUnavailable> {
            self.clock()?;
            let mut rows = self.rows.lock().map_err(|_| AccountNoticesUnavailable)?;
            if let Some(row) = rows.iter_mut().find(|row| row.notice_id == notice_id) {
                change(row);
            }
            Ok(())
        }
    }

    #[async_trait]
    impl AccountNoticeStore for InMemoryAccountNoticeStore {
        async fn record(
            &self,
            notice: &AccountDisableNotice,
        ) -> Result<bool, AccountNoticesUnavailable> {
            let now = self.clock()?;
            let mut rows = self.rows.lock().map_err(|_| AccountNoticesUnavailable)?;
            if rows.iter().any(|row| row.notice_id == notice.notice_id) {
                return Ok(false);
            }
            rows.push(StoredNotice {
                notice_id: notice.notice_id.clone(),
                subject: Some(notice.subject.clone()),
                disabled_at: notice.disabled_at.clone(),
                received_at: now.clone(),
                due_at: now,
                finished: false,
            });
            Ok(true)
        }

        async fn due(
            &self,
            limit: usize,
        ) -> Result<Vec<DueAccountNotice>, AccountNoticesUnavailable> {
            let now = self.clock()?;
            let rows = self.rows.lock().map_err(|_| AccountNoticesUnavailable)?;
            let mut due: Vec<_> = rows
                .iter()
                .filter(|row| !row.finished && row.due_at <= now)
                .collect();
            due.sort_by(|left, right| left.due_at.cmp(&right.due_at));
            Ok(due
                .into_iter()
                .take(limit)
                .filter_map(|row| {
                    Some(DueAccountNotice {
                        notice: AccountDisableNotice {
                            notice_id: row.notice_id.clone(),
                            subject: row.subject.clone()?,
                            disabled_at: row.disabled_at.clone(),
                        },
                        received_at: row.received_at.clone(),
                    })
                })
                .collect())
        }

        async fn put_off(
            &self,
            notice_id: &str,
            until: &str,
        ) -> Result<(), AccountNoticesUnavailable> {
            self.change(notice_id, |row| {
                if !row.finished {
                    row.due_at = until.to_owned();
                }
            })
        }

        async fn finish(&self, notice_id: &str) -> Result<(), AccountNoticesUnavailable> {
            self.change(notice_id, |row| {
                row.finished = true;
                row.subject = None;
            })
        }
    }

    /// A source whose answers a test sets. Everyone can sign in, and was
    /// never disabled, until named otherwise.
    #[derive(Default)]
    pub struct KnownAccounts {
        absent: Mutex<Vec<SubjectId>>,
        disabled: Mutex<Vec<(SubjectId, i64)>>,
        silent: Mutex<bool>,
        asked: Mutex<Vec<Vec<SubjectId>>>,
    }

    impl KnownAccounts {
        /// From now on `subject` cannot sign in, or can again.
        pub fn set_present(&self, subject: &SubjectId, present: bool) {
            let mut absent = self.absent.lock().unwrap();
            absent.retain(|known| known != subject);
            if !present {
                absent.push(subject.clone());
            }
        }

        /// From now on the source names `at` as when `subject` was last
        /// disabled, in milliseconds since the Unix epoch, or names no
        /// such time. It is named only while they can sign in.
        pub fn set_last_disabled(&self, subject: &SubjectId, at: Option<i64>) {
            let mut disabled = self.disabled.lock().unwrap();
            disabled.retain(|(known, _)| known != subject);
            disabled.extend(at.map(|at| (subject.clone(), at)));
        }

        /// While set, no question is answered.
        pub fn fall_silent(&self, silent: bool) {
            *self.silent.lock().unwrap() = silent;
        }

        /// Every question so far, answered or not.
        pub fn asked(&self) -> Vec<Vec<SubjectId>> {
            self.asked.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl AccountPresence for KnownAccounts {
        async fn present(
            &self,
            subjects: &[SubjectId],
        ) -> Result<Vec<AccountAnswer>, AccountPresenceUnknown> {
            self.asked.lock().unwrap().push(subjects.to_vec());
            if *self.silent.lock().unwrap() {
                return Err(AccountPresenceUnknown);
            }
            let absent = self.absent.lock().unwrap();
            let disabled = self.disabled.lock().unwrap();
            let answer = |subject: &SubjectId| {
                let present = !absent.contains(subject);
                let last = disabled.iter().find(|(known, _)| known == subject);
                AccountAnswer {
                    present,
                    last_disabled_ms: last.map(|(_, at)| *at).filter(|_| present),
                }
            };
            Ok(subjects.iter().map(answer).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn due(disabled_at: &str, received_at: &str) -> DueAccountNotice {
        DueAccountNotice {
            notice: AccountDisableNotice {
                notice_id: "notice-1".into(),
                subject: SubjectId::new("person-a"),
                disabled_at: disabled_at.into(),
            },
            received_at: received_at.into(),
        }
    }

    #[test]
    fn a_notice_covers_what_was_authorized_up_to_the_grace_after_it() {
        // Late or on time, the moment the source names is what counts.
        let late = due("2026-12-24T08:00:00Z", "2026-12-24T20:00:00Z");
        assert_eq!(late.covers_until().unwrap(), "2026-12-24T08:05:00Z");
        let prompt = due("2026-12-24T08:00:00Z", "2026-12-24T08:00:02Z");
        assert_eq!(prompt.covers_until().unwrap(), "2026-12-24T08:05:00Z");
        // The source's clock may run ahead of the store's by the grace.
        let ahead = due("2026-12-24T08:05:00Z", "2026-12-24T08:00:00Z");
        assert_eq!(ahead.covers_until().unwrap(), "2026-12-24T08:10:00Z");
    }

    #[test]
    fn a_notice_dated_far_ahead_counts_from_its_arrival() {
        let ahead = due("2026-12-24T08:05:01Z", "2026-12-24T08:00:00Z");
        assert_eq!(ahead.covers_until().unwrap(), "2026-12-24T08:05:00Z");
        let far = due("2027-06-01T00:00:00Z", "2026-12-24T08:00:00Z");
        assert_eq!(far.covers_until().unwrap(), "2026-12-24T08:05:00Z");
    }

    #[test]
    fn a_notice_with_an_unreadable_stamp_covers_nothing() {
        assert_eq!(
            due("yesterday", "2026-12-24T08:00:00Z").covers_until(),
            None
        );
        assert_eq!(due("2026-12-24T08:00:00Z", "").covers_until(), None);
    }

    #[test]
    fn a_header_counts_only_when_it_came_once() {
        let headers = vec![
            ("x-one".to_owned(), "a".to_owned()),
            ("x-two".to_owned(), "b".to_owned()),
            ("x-two".to_owned(), "c".to_owned()),
        ];
        let delivery = AccountNoticeDelivery {
            headers: &headers,
            body: b"",
        };
        assert_eq!(delivery.header("x-one"), Some("a"));
        assert_eq!(delivery.header("x-two"), None);
        assert_eq!(delivery.header("x-three"), None);
    }

    #[tokio::test]
    async fn a_notice_is_recorded_once_and_forgets_its_person_when_finished() {
        let store = InMemoryAccountNoticeStore::default();
        store.set_now("2026-12-24T08:00:00Z");
        let notice = due("2026-12-24T07:59:58Z", "").notice;
        assert_eq!(store.record(&notice).await, Ok(true));
        assert_eq!(store.record(&notice).await, Ok(false));
        assert_eq!(store.rows().len(), 1);
        assert_eq!(store.due(8).await.unwrap()[0].notice, notice);

        // Put off, it is not due until the store's clock gets there.
        store
            .put_off("notice-1", "2026-12-24T08:04:58Z")
            .await
            .unwrap();
        assert_eq!(store.due(8).await.unwrap(), Vec::new());
        store.set_now("2026-12-24T08:04:58Z");
        assert_eq!(store.due(8).await.unwrap().len(), 1);

        store.finish("notice-1").await.unwrap();
        assert_eq!(store.due(8).await.unwrap(), Vec::new());
        assert_eq!(store.rows()[0].subject, None);
        // A finished notice stays recorded, so a repeat is not taken up again.
        assert_eq!(store.record(&notice).await, Ok(false));
    }

    #[tokio::test]
    async fn nobody_is_answered_for_through_a_source_that_cannot_be_asked() {
        let asked = [SubjectId::new("person-a")];
        assert_eq!(
            UnaskedAccounts.present(&asked).await,
            Err(AccountPresenceUnknown)
        );
    }
}
