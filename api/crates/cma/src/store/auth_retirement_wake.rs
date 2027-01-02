//! Persist subject sign-in and consume browser-bound service authorization.

use super::*;
use crate::store::{
    sandbox_mongo::{
        commit_transaction, is_confirmed_body_retry, is_duplicate_key, start_transaction,
        CommitOutcome, TRANSACTION_ATTEMPTS,
    },
    transaction_terminal::GuardedTerminal as _,
};
use cma_auth::{
    access_publication::{publication, Action, MarkFence, MarkRead, Observation, Transaction},
    SignInSubject,
};
use mongodb::ClientSession;
use std::ops::ControlFlow;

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

    // formal: blocked — Reuse an open owner's mark or fence, create and read the winning mark before commit. | async, MongoDB | Decided by access_publication::publication. | store::account_erasure::race_tests::access::marked_publication_checks_deletion_under_the_fence_before_writing
    pub(super) async fn take_access_mark(
        &self,
        owner: &SubjectId,
    ) -> Result<Option<String>, StoreError> {
        use crate::store::account_deletions::{erasing_in_session, fence_subject_in_session};
        let db = self.client.database(&self.subjects.namespace().db);
        let admissions: Collection<Document> = majority_collection(&db, "sandbox_admissions");
        let filter = doc! { "_id":owner.as_str() };
        let projection = doc! { "_id":1, "access_mark":1 };
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        let row = admissions
            .find_one(filter.clone())
            .projection(projection.clone())
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        if let Some(mark) = access_mark_read(owner, row.as_ref(), MarkRead::Initial)? {
            let closed = erasing_in_session(&db, owner, &mut session)
                .await
                .map_err(unavailable)?;
            return match publication(Observation::Admission {
                closed,
                reuse: true,
            }) {
                Action::UseMark => Ok(Some(mark)),
                Action::Closed => Ok(None),
                _ => Err(StoreError::Unavailable("missing access mark".into())),
            };
        }
        for attempt in 0..TRANSACTION_ATTEMPTS {
            tokio::time::sleep(crate::store::sandbox_mongo::transient_retry_delay(attempt)).await;
            start_transaction(&mut session).await.map_err(unavailable)?;
            let result = async {
                let closed = fence_subject_in_session(&db, owner, &mut session).await?;
                match publication(Observation::Admission {
                    closed,
                    reuse: false,
                }) {
                    Action::CreateMark => {}
                    Action::Closed => return Ok(None),
                    _ => return Err(StoreError::Unavailable("missing access mark".into()).into()),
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
                let mark = access_mark_read(owner, row.as_ref(), MarkRead::Winner)?;
                Ok::<_, Failure>(mark)
            }
            .await;
            match finish_access(&mut session, result, true).await? {
                ControlFlow::Break(mark) => return Ok(mark),
                ControlFlow::Continue(()) => continue,
            }
        }
        Err(StoreError::Unavailable(
            "access admission remained contended".into(),
        ))
    }

    // formal: blocked — Fence the original mark, read deletion under the fence and write the expected subject in that transaction. | async, MongoDB | Decided by access_publication::publication. | store::account_erasure::race_tests::access::marked_publication_checks_deletion_under_the_fence_before_writing
    pub(super) async fn publish_marked_access(
        &self,
        mark: &str,
        previous: SignInSubject<'_>,
        state: SubjectAuthState,
    ) -> Result<bool, StoreError> {
        use crate::store::account_deletions::erasing_in_session;
        match publication(Observation::Prepare {
            mark,
            handle: state.access_handle.is_some(),
            expected: previous,
        }) {
            Action::TakeFence => {}
            Action::Refuse => return Ok(false),
            _ => {
                return Err(StoreError::Unavailable(
                    "could not persist authorization".into(),
                ))
            }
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
            let fence = |closed| {
                publication(Observation::Fence {
                    before: mark,
                    fence: MarkFence::Matched(held.matched_count),
                    expected: previous,
                    closed,
                })
            };
            match fence(None) {
                Action::CheckStanding => {}
                Action::Refuse => return Ok(None),
                _ => {
                    return Err(Failure::Driver(mongodb::error::Error::custom(
                        "could not persist authorization",
                    )))
                }
            }
            let closed = erasing_in_session(&db, &state.subject, &mut session).await?;
            let previous = match fence(Some(closed)) {
                Action::Write(version) => version,
                Action::Refuse => return Ok(None),
                _ => {
                    return Err(Failure::Driver(mongodb::error::Error::custom(
                        "could not persist authorization",
                    )))
                }
            };
            let written = self
                .write_subject(previous, state, Some(&mut session))
                .await?;
            Ok::<_, Failure>(written.then_some(()))
        }
        .await;
        match finish_access(&mut session, result, false).await? {
            ControlFlow::Break(value) => Ok(value.is_some()),
            ControlFlow::Continue(()) => Err(StoreError::Unavailable(
                "could not persist authorization".into(),
            )),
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

// formal: blocked — Distinguish a missing mark from invalid BSON and read the winning scalar mark. | cross-crate call | cma-auth proves access_publication::publication. CMA passes expected and stored owners, field presence, scalar text and read stage. | store::account_erasure::race_tests::access::marked_publication_checks_deletion_under_the_fence_before_writing
fn access_mark_read(
    owner: &SubjectId,
    row: Option<&Document>,
    stage: MarkRead,
) -> Result<Option<String>, StoreError> {
    let text = row.and_then(|doc| doc.get_str("access_mark").ok());
    let choice = publication(Observation::Mark {
        owner: owner.as_str(),
        stored: row.map(|doc| doc.get_str("_id").ok()),
        present: row.is_some_and(|doc| doc.contains_key("access_mark")),
        text,
        stage,
    });
    match (choice, text) {
        (Action::InvalidOwner, _) => Err(StoreError::Malformed("invalid access owner".into())),
        (Action::InvalidMark, _) => Err(StoreError::Malformed("invalid access mark".into())),
        (Action::CheckStanding | Action::UseMark, Some(value)) => Ok(Some(value.to_owned())),
        (Action::CreateMark, None) => Ok(None),
        _ => Err(StoreError::Unavailable("missing access mark".into())),
    }
}

// formal: blocked — Abort every unwritten body and await the terminal command before reporting a mark or publication. | async, MongoDB | Decided by access_publication::publication. | store::account_erasure::race_tests::access::marked_publication_checks_deletion_under_the_fence_before_writing
async fn finish_access<T>(
    session: &mut ClientSession,
    result: Result<Option<T>, Failure>,
    admission: bool,
) -> Result<ControlFlow<Option<T>>, StoreError> {
    use ControlFlow::{Break, Continue};
    let finish = |outcome| publication(Observation::Finish { admission, outcome });
    let body = match &result {
        Ok(Some(_)) => Transaction::Written,
        Ok(None) => Transaction::Refused,
        Err(Failure::Invalid(_)) => Transaction::Invalid,
        Err(Failure::Driver(error)) if is_confirmed_body_retry(error) => {
            Transaction::ConfirmedRetry
        }
        Err(Failure::Driver(_)) => Transaction::Uncertain,
    };
    let (decision, result) = match finish(body) {
        Action::Commit => match commit_transaction(session).await {
            CommitOutcome::Committed => (finish(Transaction::Committed), result),
            CommitOutcome::Retry(_) => (finish(Transaction::ConfirmedRetry), result),
            CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                (finish(Transaction::Uncertain), Err(Failure::Driver(error)))
            }
        },
        decision => {
            session.abort_guarded().await.map_err(unavailable)?;
            (decision, result)
        }
    };
    match (decision, result) {
        (Action::Confirmed, Ok(Some(value))) => Ok(Break(Some(value))),
        (Action::Refuse | Action::Closed, _) => Ok(Break(None)),
        (Action::RetryTransaction, _) => Ok(Continue(())),
        (Action::Invalid, Err(Failure::Invalid(error))) => Err(error),
        (Action::Unavailable, Err(Failure::Driver(error))) => Err(unavailable(error)),
        _ => Err(StoreError::Unavailable(
            "could not persist authorization".into(),
        )),
    }
}
