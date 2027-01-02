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
        match self.write_subject(previous, state, None).await {
            Ok(written) => Ok(written),
            Err(Failure::Driver(error)) => Err(unavailable(error)),
            Err(Failure::Invalid(error)) => Err(error),
        }
    }

    // formal: no decision — Read the shared mark before the provider exchange and create it only under the subject fence.
    pub(super) async fn take_access_mark(
        &self,
        owner: &SubjectId,
    ) -> Result<Option<String>, StoreError> {
        use crate::store::account_deletions::{erasing_in_session, fence_subject_in_session};
        let db = self.client.database(&self.subjects.namespace().db);
        let admissions: Collection<Document> = majority_collection(&db, "sandbox_admissions");
        let filter = doc! { "_id":owner.as_str() };
        let projection = doc! { "_id":1, "access_mark":1 };
        let read = |row: Document| {
            if row.get_str("_id").ok() != Some(owner.as_str()) {
                return Err(StoreError::Malformed("invalid access owner".into()));
            }
            match row.get("access_mark") {
                None => Ok(None),
                Some(mongodb::bson::Bson::String(value)) if !value.is_empty() => {
                    Ok(Some(value.clone()))
                }
                _ => Err(StoreError::Malformed("invalid access mark".into())),
            }
        };
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        let row = admissions
            .find_one(filter.clone())
            .projection(projection.clone())
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        if let Some(mark) = row.map(read).transpose()?.flatten() {
            let closed = erasing_in_session(&db, owner, &mut session)
                .await
                .map_err(unavailable)?;
            return Ok((!closed).then_some(mark));
        }
        for attempt in 0..TRANSACTION_ATTEMPTS {
            tokio::time::sleep(crate::store::sandbox_mongo::transient_retry_delay(attempt)).await;
            start_transaction(&mut session).await.map_err(unavailable)?;
            let result = async {
                if fence_subject_in_session(&db, owner, &mut session).await? {
                    return Ok(None);
                }
                admissions
                    .update_one(
                        doc! { "_id":owner.as_str(), "access_mark":{ "$exists":false } },
                        doc! { "$set":{ "access_mark":uuid::Uuid::new_v4().to_string() } },
                    )
                    .session(&mut session)
                    .await?;
                let row = admissions
                    .find_one(filter.clone())
                    .projection(projection.clone())
                    .session(&mut session)
                    .await?;
                let mark = row
                    .map(read)
                    .transpose()?
                    .flatten()
                    .ok_or_else(|| StoreError::Unavailable("missing access mark".into()))?;
                Ok::<_, Failure>(Some(mark))
            }
            .await;
            match result {
                Ok(Some(mark)) => match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => return Ok(Some(mark)),
                    CommitOutcome::Retry(_) => continue,
                    CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                        return Err(unavailable(error))
                    }
                },
                other => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    match other {
                        Ok(_) => return Ok(None),
                        Err(Failure::Driver(error)) if is_confirmed_body_retry(&error) => continue,
                        Err(Failure::Driver(error)) => return Err(unavailable(error)),
                        Err(Failure::Invalid(error)) => return Err(error),
                    }
                }
            }
        }
        Err(StoreError::Unavailable(
            "access admission remained contended".into(),
        ))
    }

    // formal: core — A scalar equality write holds the original owner's mark until standing and the subject write commit. | person_access::may_publish
    pub(super) async fn publish_marked_access(
        &self,
        mark: &str,
        previous: SignInSubject<'_>,
        state: SubjectAuthState,
    ) -> Result<bool, StoreError> {
        use crate::store::account_deletions::erasing_in_session;
        if mark.is_empty()
            || state.access_handle.is_none()
            || matches!(previous, SignInSubject::Unfenced)
        {
            return Ok(false);
        }
        let db = self.client.database(&self.subjects.namespace().db);
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let result = async {
            let held = db
                .collection::<Document>("sandbox_admissions")
                .update_one(
                    doc! { "_id":state.subject.as_str(), "access_mark":mark,
                        "$expr":{ "$and":[
                            { "$eq":[{ "$type":"$_id" }, "string"] },
                            { "$eq":[{ "$type":"$access_mark" }, "string"] },
                        ] }
                    },
                    doc! { "$inc":{ "fence":1_i64 } },
                )
                .session(&mut session)
                .await?;
            let now = (held.matched_count == 1).then_some(mark);
            let erasing =
                now.is_some() && erasing_in_session(&db, &state.subject, &mut session).await?;
            if !cma_auth::person_access::may_publish(mark, now, erasing) {
                return Ok(false);
            }
            self.write_subject(previous, state, Some(&mut session))
                .await
        }
        .await;
        match result {
            Ok(true) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(true),
                CommitOutcome::Retry(_) => Ok(false),
                CommitOutcome::Failed(error) | CommitOutcome::Unknown(error) => {
                    Err(unavailable(error))
                }
            },
            other => {
                session.abort_guarded().await.map_err(unavailable)?;
                match other {
                    Ok(_) => Ok(false),
                    Err(Failure::Driver(error)) if is_confirmed_body_retry(&error) => Ok(false),
                    Err(Failure::Driver(error)) => Err(unavailable(error)),
                    Err(Failure::Invalid(error)) => Ok(false),
                }
            }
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
                if session.is_none() && state.access_handle.is_some() {
                    return Ok(false);
                }
                let insert = self.subjects.insert_one(self.subject_to_doc(state)?);
                if let Some(session) = session {
                    insert.session(session).await?;
                    return Ok(true);
                }
                let result = insert.await;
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
        let write = self.subjects.update_one(filter, vec![update]);
        let result = match session {
            Some(session) => write.session(session).await?,
            None => write.await?,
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
    StoreError::Unavailable("could not persist authorization".into())
}
