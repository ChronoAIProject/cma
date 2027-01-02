//! Publish a binding only at the owner revision that needed it.
use std::time::SystemTime;

use layer2_core::{StoreError, SubjectId};

use crate::{
    access_publication::{publication, Action, Observation},
    auth::{AuthState, RequestAuth},
    person_access::{stored_access, Renewal, RowState, StoredAccess},
    AccessHandle, DurableSubjectTokens, SignInSubject, SubjectAuthState,
};

pub(super) struct Fetched {
    pub mark: String,
    pub handle: AccessHandle,
    pub tokens: DurableSubjectTokens,
}

// formal: core — Read the token's lifetime and the two renewal sources at one instant. | person_access::stored_access
pub(in crate::auth) fn stored(current: Option<&SubjectAuthState>) -> StoredAccess {
    stored_access(
        current.is_some(),
        current.map_or(Renewal::Absent, SubjectAuthState::renewal),
        current.is_some_and(|row| row.usable_tokens(SystemTime::now()).is_some()),
    )
}

// formal: no decision — Keep provider and owner information out of persistence errors.
fn unavailable() -> StoreError {
    StoreError::Unavailable("provider access publication could not be confirmed".into())
}

impl AuthState {
    /// A running lease or unreadable row leaves retirement with the owner.
    // formal: blocked — Read once, check the row before the lease clock and call stored only after the lease clears. | async, MongoDB | Decided by access_retirement::retirement and person_access::stored_access. | auth::person_access::tests::a_reader_adopts_a_due_handle_between_renewals_and_finishes_the_handover
    pub async fn retirement_access(&self, owner: &SubjectId) -> Option<StoredAccess> {
        use crate::access_retirement::{retirement, Action, Observation};
        let read = self.store.subject(owner).await;
        let observation = match &read {
            Err(_) => Observation::Unreadable,
            Ok(None) => Observation::Absent,
            Ok(Some(row)) => Observation::Row {
                valid: row.validate().is_ok(),
                owner: owner.as_str(),
                subject: row.subject.as_str(),
            },
        };
        match (retirement(observation), &read) {
            (Action::Access(access), _) => access,
            (Action::CheckLease, Ok(Some(row))) => {
                let remaining_nanos = row
                    .refresh_lease
                    .as_ref()
                    .and_then(|lease| lease.expires_at.duration_since(SystemTime::now()).ok())
                    .map(|left| left.as_nanos());
                match retirement(Observation::Lease { remaining_nanos }) {
                    Action::ReadStored => Some(stored(Some(row))),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    // formal: blocked — Reread before returning any displaced pair. | async, subject store and HTTP | Decided by access_publication::publication. | auth::person_access::tests::publication_tests::a_return_waits_for_the_owner_read_even_after_a_definite_refusal
    pub(in crate::auth) async fn return_if_displaced(
        &self,
        subject: &SubjectId,
        handle: &AccessHandle,
        pending: Option<SignInSubject<'_>>,
    ) -> Result<Option<SubjectAuthState>, StoreError> {
        let result = self.store.subject(subject).await;
        let row = result.as_ref().ok().and_then(Option::as_ref);
        let read = result.as_ref().ok().map(|row| match row {
            None => RowState::Absent,
            Some(row) => RowState::Row {
                incarnation: &row.incarnation,
                revision: row.revision,
            },
        });
        match publication(Observation::Readback {
            offered: handle.binding_id.expose(),
            pending,
            read,
            owner: row.is_some_and(|row| row.subject == *subject),
            valid: row.is_some_and(|row| row.validate().is_ok()),
            stored: row
                .and_then(|row| row.access_handle.as_ref())
                .map(|h| h.binding_id.expose()),
        }) {
            Action::GiveBack => {
                let _ = super::fetch::give_back(self, handle).await;
            }
            Action::Keep => {}
            _ => return Err(unavailable()),
        }
        result
    }

    // formal: blocked — Write before waking retirement and discovery, then read the winner. | async, subject store and discovery wakes | Decided by access_publication::publication and person_access::stored_access. | auth::person_access::tests::publication_tests::publication_orders_the_write_hints_and_winner_read
    pub(super) async fn publish_access(
        &self,
        request: &RequestAuth,
        current: Option<&SubjectAuthState>,
        fetched: Fetched,
    ) -> Result<SubjectAuthState, StoreError> {
        let subject = &request.subject;
        let handle = fetched.handle;
        let mut next = SubjectAuthState::new(
            subject.clone(),
            request.authorization.clone(),
            request.profile.clone(),
            Some(fetched.tokens),
        );
        next.access_handle = Some(handle.clone());
        let access = stored(current);
        let invalid = current.and_then(|row| row.validate().err());
        let step = publication(Observation::Offer {
            stored: access,
            owner: current.is_some_and(|row| row.subject == *subject),
            leased: current.is_some_and(|row| row.refresh_lease.is_some()),
            valid: invalid.is_none(),
            revision: current.map_or(0, |row| row.revision),
            generation: current.map_or(0, |row| row.token_generation),
        });
        let previous = match (step, current, invalid) {
            (Action::Insert, None, _) => Some(SignInSubject::Absent),
            (
                Action::Replace {
                    revision,
                    generation,
                },
                Some(row),
                None,
            ) => {
                next.revision = revision;
                next.token_generation = generation;
                Some(SignInSubject::Current {
                    incarnation: &row.incarnation,
                    revision: row.revision,
                })
            }
            (Action::Invalid, _, Some(error)) => return Err(error),
            (Action::Reconcile, _, _) => None,
            _ => return Err(unavailable()),
        };
        let incarnation = next.incarnation.clone();
        // Exhaustion leaves no pending write. Read back even then, since a
        // concurrent sign-in may already have retained this binding.
        let pending = match previous {
            None => None,
            Some(expected) => {
                let reply = self
                    .store
                    .publish_fetched_access(&fetched.mark, expected, next)
                    .await;
                match publication(Observation::Write {
                    refused: matches!(reply, Ok(false)),
                    uncertain: reply.is_err(),
                }) {
                    Action::WakeAndRead => {
                        self.notify_retirement_wake();
                        self.wake_for_access(subject).await;
                        return self.current_access(subject).await;
                    }
                    Action::Reconcile => None,
                    Action::Pending => Some(expected),
                    _ => return Err(unavailable()),
                }
            }
        };
        let row = self
            .return_if_displaced(subject, &handle, pending)
            .await?
            .ok_or_else(unavailable)?;
        let winner = |stored| {
            publication(Observation::Winner {
                owner: row.subject == *subject,
                stored,
                incarnation: row.incarnation == incarnation,
                // AccessHandle::eq compares both the ID and the signing key. A missing
                // or different stored pair suppresses the wake. Access is still read.
                pair: row.access_handle.as_ref() == Some(&handle),
            })
        };
        let Action::CheckAccess { wake } = winner(None) else {
            return Err(unavailable());
        };
        if wake {
            self.wake_for_access(subject).await;
        }
        match winner(Some(stored(Some(&row)))) {
            Action::Accept => Ok(row),
            _ => Err(unavailable()),
        }
    }

    // formal: no decision — Send the two discovery hints after publication has been confirmed.
    async fn wake_for_access(&self, subject: &SubjectId) {
        self.store.wake_waiting_creations(subject);
        self.notify_sandbox_renewals(subject).await;
    }

    // formal: blocked — Read and validate the winning subject before accepting its access. | async, subject store | Decided by access_publication::publication and person_access::stored_access. | auth::person_access::tests::publication_tests::publication_orders_the_write_hints_and_winner_read
    pub(super) async fn current_access(
        &self,
        subject: &SubjectId,
    ) -> Result<SubjectAuthState, StoreError> {
        let row = self.store.subject(subject).await?.ok_or_else(unavailable)?;
        row.validate()?;
        let winner = |stored| {
            publication(Observation::Winner {
                owner: row.subject == *subject,
                stored,
                incarnation: false,
                pair: false,
            })
        };
        let Action::CheckAccess { .. } = winner(None) else {
            return Err(unavailable());
        };
        match winner(Some(stored(Some(&row)))) {
            Action::Accept => Ok(row),
            _ => Err(unavailable()),
        }
    }
}
