//! Publish a binding only at the owner revision that needed it.
use std::time::SystemTime;

use layer2_core::{StoreError, SubjectId};

use crate::{
    auth::{AuthState, RequestAuth},
    next_auth_counter,
    person_access::{
        fetched_handle, stored_access, unconfirmed_write, FetchedHandle, Renewal, RowState,
        StoredAccess, UnconfirmedWrite,
    },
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
    // formal: blocked — Read once, check the row before the lease clock and call stored only after the lease clears. | async, MongoDB | Decided by access_retirement::retirement and person_access::stored_access. | a_reader_adopts_a_due_handle_between_renewals_and_finishes_the_handover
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

    // formal: core — A write may arrive after readback unless its exact condition has been displaced. | person_access::unconfirmed_write
    pub(in crate::auth) async fn return_if_displaced(
        &self,
        subject: &SubjectId,
        handle: &AccessHandle,
        offered_at: Option<SignInSubject<'_>>,
    ) -> Result<Option<SubjectAuthState>, StoreError> {
        let result = self.store.subject(subject).await;
        let read = match &result {
            Ok(Some(row)) if row.subject == *subject && row.validate().is_ok() => {
                Some(RowState::Row {
                    incarnation: &row.incarnation,
                    revision: row.revision,
                })
            }
            Ok(None) => Some(RowState::Absent),
            _ => None,
        };
        let stored = result
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .and_then(|row| row.access_handle.as_ref())
            .map(|handle| handle.binding_id.expose());
        let needed = match offered_at {
            Some(SignInSubject::Absent) => Some(RowState::Absent),
            Some(SignInSubject::Current {
                incarnation,
                revision,
            }) => Some(RowState::Row {
                incarnation,
                revision,
            }),
            Some(SignInSubject::Unfenced) => return Err(unavailable()),
            None => None,
        };
        match unconfirmed_write(handle.binding_id.expose(), needed, read, stored) {
            UnconfirmedWrite::Leave => return Err(unavailable()),
            UnconfirmedWrite::Stored => {}
            UnconfirmedWrite::GiveBack => {
                let _ = super::fetch::give_back(self, handle).await;
            }
        }
        result
    }

    // formal: core — Offer the complete row at exactly the observed revision and recover a lost acknowledgement by reading it back. | person_access::fetched_handle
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
        let decision = fetched_handle(stored(current));
        let previous = match (decision, current) {
            (FetchedHandle::Insert, None) => Some(SignInSubject::Absent),
            (FetchedHandle::Replace, Some(row))
                if row.subject == *subject && row.refresh_lease.is_none() =>
            {
                row.validate()?;
                next.revision = next_auth_counter(row.revision)?;
                next.token_generation = next_auth_counter(row.token_generation)?;
                Some(SignInSubject::Current {
                    incarnation: &row.incarnation,
                    revision: row.revision,
                })
            }
            _ => None,
        };
        let incarnation = next.incarnation.clone();
        // Only a write error can leave a compare-and-swap still in flight.
        let pending = match previous {
            None => None,
            Some(expected) => match self
                .store
                .publish_fetched_access(&fetched.mark, expected, next)
                .await
            {
                Ok(true) => {
                    self.notify_retirement_wake();
                    self.wake_for_access(subject).await;
                    return self.current_access(subject).await;
                }
                Ok(false) => None,
                Err(_) => Some(expected),
            },
        };
        let row = self
            .return_if_displaced(subject, &handle, pending)
            .await?
            .ok_or_else(unavailable)?;
        if row.incarnation == incarnation && row.access_handle.as_ref() == Some(&handle) {
            self.wake_for_access(subject).await;
        }
        if stored(Some(&row)) != StoredAccess::Working {
            return Err(unavailable());
        }
        Ok(row)
    }

    // formal: no decision — Send the two discovery hints after publication has been confirmed.
    async fn wake_for_access(&self, subject: &SubjectId) {
        self.store.wake_waiting_creations(subject);
        self.notify_sandbox_renewals(subject).await;
    }

    // formal: core — A sign-in may already have displaced the newly committed handle. | person_access::stored_access
    pub(super) async fn current_access(
        &self,
        subject: &SubjectId,
    ) -> Result<SubjectAuthState, StoreError> {
        let row = self.store.subject(subject).await?.ok_or_else(unavailable)?;
        row.validate()?;
        if row.subject != *subject || stored(Some(&row)) != StoredAccess::Working {
            return Err(unavailable());
        }
        Ok(row)
    }
}
