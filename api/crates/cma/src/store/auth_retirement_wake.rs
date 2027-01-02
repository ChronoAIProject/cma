//! Persist subject sign-in and consume browser-bound service authorization.

use super::*;
use crate::store::{
    sandbox_mongo::{
        commit_transaction, is_confirmed_body_retry, is_duplicate_key, start_transaction,
        CommitOutcome, TRANSACTION_ATTEMPTS,
    },
    transaction_terminal::GuardedTerminal as _,
};
use cma_auth::SignInSubject;
use mongodb::ClientSession;

enum Failure {
    Driver(mongodb::error::Error),
    Invalid(StoreError),
}

impl From<mongodb::error::Error> for Failure {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

impl From<StoreError> for Failure {
    fn from(error: StoreError) -> Self {
        Self::Invalid(error)
    }
}

impl MongoAuthStore {
    pub(super) async fn take_bound_service_authorization(
        &self,
        id: &SecretDigest,
        binding: &SecretDigest,
    ) -> Result<Option<LoginAttempt>, StoreError> {
        for attempt in 0..TRANSACTION_ATTEMPTS {
            tokio::time::sleep(crate::store::sandbox_mongo::transient_retry_delay(attempt)).await;
            let mut session = self.client.start_session().await.map_err(unavailable)?;
            start_transaction(&mut session).await.map_err(unavailable)?;
            match self
                .take_authorization_in_session(id, binding, &mut session)
                .await
            {
                Ok(Some(authorization)) => match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => return Ok(Some(authorization)),
                    CommitOutcome::Retry(_) => continue,
                    CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                        return Err(unavailable(error));
                    }
                },
                result => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    match result {
                        Ok(authorization) => return Ok(authorization),
                        Err(Failure::Driver(error)) if is_confirmed_body_retry(&error) => continue,
                        Err(Failure::Driver(error)) => return Err(unavailable(error)),
                        Err(Failure::Invalid(error)) => return Err(error),
                    }
                }
            }
        }
        Err(StoreError::Unavailable(
            "service authorization retry budget exhausted".into(),
        ))
    }

    async fn take_authorization_in_session(
        &self,
        id: &SecretDigest,
        binding: &SecretDigest,
        session: &mut ClientSession,
    ) -> Result<Option<LoginAttempt>, Failure> {
        let mut filter = attempt_filter(id, binding);
        filter.insert("expires_at", doc! { "$gt": DateTime::now() });
        filter.insert("service_authorization", doc! { "$type": "object" });
        let Some(document) = self
            .login_attempts
            .find_one_and_delete(filter)
            .session(&mut *session)
            .await?
        else {
            return Ok(None);
        };
        let attempt = self.login_from_doc(document)?;
        let intent = attempt.service_authorization.as_ref().ok_or_else(|| {
            StoreError::Malformed("service authorization intent is absent".into())
        })?;
        let login = self
            .browser_logins
            .find_one(doc! {
                "_id": binary(*binding.as_bytes()),
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "subject": intent.subject.as_str(),
                "expires_at": { "$gt": DateTime::now() },
                "revoked": { "$ne": true },
            })
            .session(session)
            .await?;
        Ok(login.map(|_| attempt))
    }

    pub(super) async fn write_auth_subject(
        &self,
        previous: SignInSubject<'_>,
        state: SubjectAuthState,
    ) -> Result<bool, StoreError> {
        match self.write_subject(previous, state).await {
            Ok(written) => Ok(written),
            Err(Failure::Driver(error)) => Err(unavailable(error)),
            Err(Failure::Invalid(error)) => Err(error),
        }
    }

    // formal: core — Serialize a first binding with erasure before sending the insert. Commit resolution stays on this transaction. | transactions::rules::body_retry
    async fn insert_access(&self, state: SubjectAuthState) -> Result<bool, Failure> {
        let db = self.client.database(&self.subjects.namespace().db);
        let subject = state.subject.clone();
        let row = self.subject_to_doc(state)?;
        let mut session = self.client.start_session().await?;
        start_transaction(&mut session).await?;
        let result = async {
            if crate::store::account_deletions::fence_subject_in_session(
                &db,
                &subject,
                &mut session,
            )
            .await?
            {
                return Ok(false);
            }
            self.subjects.insert_one(row).session(&mut session).await?;
            Ok::<_, mongodb::error::Error>(true)
        }
        .await;
        match result {
            Ok(true) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(true),
                CommitOutcome::Retry(_) => Ok(false),
                CommitOutcome::Failed(error) | CommitOutcome::Unknown(error) => Err(error.into()),
            },
            other => {
                session.abort_guarded().await?;
                match other {
                    Ok(_) => Ok(false),
                    Err(error) if is_confirmed_body_retry(&error) => Ok(false),
                    Err(error) => Err(error.into()),
                }
            }
        }
    }

    async fn write_subject(
        &self,
        previous: SignInSubject<'_>,
        state: SubjectAuthState,
    ) -> Result<bool, Failure> {
        let mut filter = doc! { "_id": state.subject.as_str(), "document_schema_version": DOCUMENT_SCHEMA_VERSION };
        match previous {
            SignInSubject::Absent if state.access_handle.is_some() => {
                return self.insert_access(state).await
            }
            SignInSubject::Absent => {
                let result = self.subjects.insert_one(self.subject_to_doc(state)?).await;
                return match result {
                    Ok(_) => Ok(true),
                    Err(error) if is_duplicate_key(&error) && is_confirmed_body_retry(&error) => {
                        Ok(false)
                    }
                    Err(error) => Err(error.into()),
                };
            }
            SignInSubject::Unfenced => {
                filter.extend(doc! {
                    "incarnation": { "$exists": false },
                    "revision": { "$exists": false },
                    "token_generation": { "$exists": false },
                    "refresh_lease": { "$exists": false },
                });
            }
            SignInSubject::Current {
                incarnation,
                revision,
            } => {
                state.validate_replacement(revision)?;
                filter.insert("incarnation", incarnation);
                let revision = i64::try_from(revision).map_err(|_| {
                    StoreError::Malformed("subject auth revision exceeds BSON".into())
                })?;
                filter.insert("revision", revision);
            }
        }
        let replacement = mongodb::bson::serialize_to_document(&self.subject_to_doc(state)?)
            .map_err(|_| StoreError::Malformed("cannot encode subject auth".into()))?;
        // Keep the historical field on subject rows written by older releases.
        let update = doc! { "$replaceWith": { "$mergeObjects": [
            { "$literal": replacement },
            { "$cond": [
                { "$ne": [{ "$type": "$retirement_wake" }, "missing"] },
                { "retirement_wake": "$retirement_wake" },
                {},
            ] },
        ] } };
        let result = self.subjects.update_one(filter, vec![update]).await?;
        Ok(result.matched_count == 1)
    }
}

fn unavailable(error: mongodb::error::Error) -> StoreError {
    tracing::warn!(
        transient = crate::store::sandbox_mongo::is_transient(&error),
        unknown_commit = error.contains_label("UnknownTransactionCommitResult"),
        "Authorization persistence failed"
    );
    StoreError::Unavailable("could not persist authorization".into())
}
