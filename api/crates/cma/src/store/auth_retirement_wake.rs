//! Publish recovery alongside the authorization transition that needs it.

use super::*;
use crate::store::{
    sandbox_mongo::{
        commit_transaction, is_duplicate_key, start_transaction, CommitOutcome,
        TRANSACTION_ATTEMPTS,
    },
    transaction_terminal::GuardedTerminal as _,
};
use cma_am_auth::SignInSubject;
use mongodb::ClientSession;

enum AuthorizationTransition<'a> {
    SignIn(SignInSubject<'a>, &'a SubjectAuthState),
    ServiceAuthorization(&'a SecretDigest, &'a SecretDigest),
}

enum Published {
    SignIn,
    ServiceAuthorization(Box<LoginAttempt>),
}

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
    pub(super) async fn sign_in_and_enqueue_retirement(
        &self,
        previous: SignInSubject<'_>,
        state: SubjectAuthState,
    ) -> Result<bool, StoreError> {
        self.publish_with_retirement_wake(AuthorizationTransition::SignIn(previous, &state))
            .await
            .map(|published| published.is_some())
    }

    pub(super) async fn take_service_authorization_and_enqueue_retirement(
        &self,
        id: &SecretDigest,
        binding: &SecretDigest,
    ) -> Result<Option<LoginAttempt>, StoreError> {
        match self
            .publish_with_retirement_wake(AuthorizationTransition::ServiceAuthorization(
                id, binding,
            ))
            .await?
        {
            Some(Published::ServiceAuthorization(attempt)) => Ok(Some(*attempt)),
            None => Ok(None),
            Some(Published::SignIn) => unreachable!("service authorization transition"),
        }
    }

    async fn publish_with_retirement_wake(
        &self,
        transition: AuthorizationTransition<'_>,
    ) -> Result<Option<Published>, StoreError> {
        for attempt in 0..TRANSACTION_ATTEMPTS {
            tokio::time::sleep(crate::store::sandbox_mongo::transient_retry_delay(attempt)).await;
            let mut session = self.client.start_session().await.map_err(unavailable)?;
            start_transaction(&mut session).await.map_err(unavailable)?;
            match self.authorization_and_wake(&transition, &mut session).await {
                Ok(Some(published)) => match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => return Ok(Some(published)),
                    CommitOutcome::Retry(_) => continue,
                    CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                        return Err(unavailable(error));
                    }
                },
                result => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    match result {
                        Ok(published) => return Ok(published),
                        Err(Failure::Driver(error))
                            if crate::store::sandbox_mongo::is_transient(&error)
                                || is_duplicate_key(&error) =>
                        {
                            continue
                        }
                        Err(Failure::Driver(error)) => return Err(unavailable(error)),
                        Err(Failure::Invalid(error)) => return Err(error),
                    }
                }
            }
        }
        Err(StoreError::Unavailable(
            "authorization wake retry budget exhausted".into(),
        ))
    }

    async fn authorization_and_wake(
        &self,
        transition: &AuthorizationTransition<'_>,
        session: &mut ClientSession,
    ) -> Result<Option<Published>, Failure> {
        match transition {
            AuthorizationTransition::SignIn(previous, state) => {
                if !self
                    .write_subject(*previous, (*state).clone(), Some(session))
                    .await?
                {
                    return Ok(None);
                }
                super::super::retirement_wake::enqueue(
                    &self.retirement_wakes,
                    &state.subject,
                    Some(session),
                )
                .await?;
                Ok(Some(Published::SignIn))
            }
            AuthorizationTransition::ServiceAuthorization(id, binding) => {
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
                    .session(&mut *session)
                    .await?;
                if login.is_none() {
                    return Ok(None);
                }
                // The callback can now lose the provider reply or exit after
                // redemption. A legacy retirement still enters durable recovery.
                super::super::retirement_wake::enqueue(
                    &self.retirement_wakes,
                    &intent.subject,
                    Some(session),
                )
                .await?;
                Ok(Some(Published::ServiceAuthorization(Box::new(attempt))))
            }
        }
    }

    pub(super) async fn write_auth_subject(
        &self,
        previous: SignInSubject<'_>,
        state: SubjectAuthState,
    ) -> Result<bool, StoreError> {
        match self.write_subject(previous, state, None).await {
            Ok(written) => Ok(written),
            Err(Failure::Driver(error)) => Err(unavailable(error)),
            Err(Failure::Invalid(error)) => Err(error),
        }
    }

    async fn write_subject(
        &self,
        previous: SignInSubject<'_>,
        state: SubjectAuthState,
        session: Option<&mut ClientSession>,
    ) -> Result<bool, Failure> {
        let mut filter = doc! { "_id": state.subject.as_str(), "document_schema_version": DOCUMENT_SCHEMA_VERSION };
        match previous {
            SignInSubject::Absent => {
                let insert = self.subjects.insert_one(self.subject_to_doc(state)?);
                let result = match session {
                    Some(session) => insert.session(session).await,
                    None => insert.await,
                };
                return match result {
                    Ok(_) => Ok(true),
                    Err(error) if is_duplicate_key(&error) => Ok(false),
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
        let update = self.subjects.update_one(
            filter,
            super::super::retirement_wake::preserve_retirement_wake(replacement),
        );
        let result = match session {
            Some(session) => update.session(session).await?,
            None => update.await?,
        };
        Ok(result.matched_count == 1)
    }
}

fn unavailable(error: mongodb::error::Error) -> StoreError {
    tracing::warn!(
        transient = crate::store::sandbox_mongo::is_transient(&error),
        unknown_commit = error.contains_label("UnknownTransactionCommitResult"),
        "Authorization persistence failed"
    );
    StoreError::Unavailable("could not persist retirement authorization".into())
}
