use std::time::{Duration, SystemTime};

use cma_am_auth::auth::service_authorization::RetirementWake;
use futures_util::TryStreamExt;
use layer2_core::{
    rfc3339_at,
    sandbox::{RetirementCredentialRecovery, Sandbox, SandboxEventKind, SandboxStoreError},
    StoreError, SubjectId,
};
use mongodb::{
    bson::{doc, DateTime, Document},
    options::ReturnDocument,
};

use super::{
    sandbox_events::read_event, sandbox_mongo::record_bson, sandboxes::read_sandbox,
    schema::DOCUMENT_SCHEMA_VERSION, MongoSandboxStore,
};

const WAKE_BATCH: i64 = 16;
const WAKE_CLAIM: Duration = Duration::from_secs(30);

#[async_trait::async_trait]
impl RetirementWake for MongoSandboxStore {
    async fn wake_retirement(&self, owner: &SubjectId) -> Result<(), StoreError> {
        let durable = self
            .retirement_wake_subjects
            .update_one(
                doc! { "_id": owner.as_str(), "document_schema_version": DOCUMENT_SCHEMA_VERSION },
                doc! { "$set": { "retirement_wake": {
                    "generation": uuid::Uuid::new_v4().to_string(),
                    "due_at": DateTime::now(),
                } } },
            )
            .await
            .map_err(|_| StoreError::Unavailable("retirement wake could not be recorded".into()))?;
        if durable.matched_count != 1 {
            return Err(StoreError::Unavailable(
                "retirement wake subject is absent".into(),
            ));
        }
        self.retirement_wake_admitted.notify_one();
        Ok(())
    }
}

// Refresh and sign-in replace encrypted subject data under the existing CAS.
// Keep the independent retirement wake even if it was admitted after that read.
pub(super) fn preserve_retirement_wake(subject: Document) -> Vec<Document> {
    vec![doc! { "$replaceWith": { "$mergeObjects": [
        { "$literal": subject },
        { "$cond": [
            { "$ne": [{ "$type": "$retirement_wake" }, "missing"] },
            { "retirement_wake": "$retirement_wake" },
            {},
        ] },
    ] } }]
}

impl MongoSandboxStore {
    pub(crate) async fn run_retirement_wake(
        &self,
        now: SystemTime,
    ) -> Result<usize, SandboxStoreError> {
        self.run_retirement_wake_page(now, WAKE_BATCH).await
    }

    pub(in crate::store) async fn run_retirement_wake_page(
        &self,
        now: SystemTime,
        limit: i64,
    ) -> Result<usize, SandboxStoreError> {
        let claim = uuid::Uuid::new_v4().to_string();
        let Some(subject) = self
            .retirement_wake_subjects
            .find_one_and_update(
                doc! {
                    "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                    "retirement_wake.generation": { "$type": "string" },
                    "retirement_wake.due_at": { "$type": "date", "$lte": DateTime::from_system_time(now) },
                },
                doc! { "$set": {
                    "retirement_wake.due_at": DateTime::from_system_time(now + WAKE_CLAIM),
                    "retirement_wake.claim": &claim,
                } },
            )
            .projection(doc! { "_id": 1, "retirement_wake": 1 })
            .sort(doc! { "retirement_wake.due_at": 1, "_id": 1 })
            .return_document(ReturnDocument::After)
            .await
            .map_err(unavailable)?
        else {
            return Ok(0);
        };
        let owner = SubjectId::new(document_string(&subject, "_id")?);
        let job = subject
            .get_document("retirement_wake")
            .map_err(|_| corrupt())?;
        let fence = doc! {
            "_id": owner.as_str(),
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "retirement_wake.generation": document_string(job, "generation")?,
            "retirement_wake.claim": claim,
        };
        let now_stamp = rfc3339_at(now);
        let mut filter = super::sandbox_quarantine::exclude(doc! {
            "owner": owner.as_str(),
            "status": "retiring",
            "work_pending": true,
            "$or": [
                {"record.work.retirement_credential_recovery": {"$exists": true},
                 "record.work.retirement_credential_recovery.admitted": null},
                {"work_ready_at": "9999-12-31T23:59:59Z"},
            ],
        });
        if let Some(after) = job.get("after") {
            filter.insert("_id", doc! { "$gt": after });
        }
        let mut rows = self
            .sandboxes
            .find(filter)
            .sort(doc! { "_id": 1 })
            .limit(limit)
            .await
            .map_err(unavailable)?;
        let mut processed = 0;
        while let Some(row) = rows.try_next().await.map_err(unavailable)? {
            let after = row.get("_id").cloned().ok_or(SandboxStoreError::Conflict)?;
            self.wake_retirement_row(row, &owner, &now_stamp).await?;
            let checkpoint = self
                .retirement_wake_subjects
                .update_one(
                    fence.clone(),
                    doc! { "$set": { "retirement_wake.after": after } },
                )
                .await
                .map_err(unavailable)?;
            if checkpoint.matched_count == 0 {
                return Ok(processed);
            }
            processed += 1;
        }
        let update = if processed as i64 == limit {
            doc! { "$set": { "retirement_wake.due_at": DateTime::from_system_time(now) },
            "$unset": { "retirement_wake.claim": "" } }
        } else {
            doc! { "$unset": { "retirement_wake": "" } }
        };
        self.retirement_wake_subjects
            .update_one(fence, update)
            .await
            .map_err(unavailable)?;
        Ok(processed)
    }

    async fn wake_retirement_row(
        &self,
        mut row: Document,
        owner: &SubjectId,
        now: &str,
    ) -> Result<(), SandboxStoreError> {
        for _ in 0..3 {
            let Ok(sandbox) = read_sandbox(&row) else {
                tracing::warn!("Retirement wake skipped an unreadable Sandbox");
                return Ok(());
            };
            if &sandbox.owner != owner
                || !sandbox.allows_retirement_credential_recovery()
                || sandbox.retirement_archive_pending()
            {
                return Ok(());
            }
            let recovery = match sandbox.work.retirement_credential_recovery {
                Some(recovery)
                    if recovery.authorization_updated && sandbox.work.ready_at.as_str() <= now =>
                {
                    return Ok(());
                }
                Some(recovery) if recovery.admitted.is_none() => recovery,
                None if self.legacy_credential_stop(&row, &sandbox).await? => {
                    RetirementCredentialRecovery {
                        newer_than_ms: 0,
                        expected_scope: [0; 32],
                        previous_token_generation: None,
                        authorization_updated: false,
                        admitted: None,
                    }
                }
                _ => return Ok(()),
            };
            let recovery = RetirementCredentialRecovery {
                authorization_updated: true,
                ..recovery
            };
            let revision = row
                .get_i64("revision")
                .map_err(|_| SandboxStoreError::Conflict)?;
            let next = revision.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
            let outcome = self
                .sandboxes
                .update_one(
                    super::sandbox_quarantine::exclude(doc! {
                        "_id": sandbox.id.as_str(), "owner": owner.as_str(), "status": "retiring",
                        "revision": revision,
                    }),
                    doc! { "$set": {
                        "revision": next, "record.revision": next,
                        "work_ready_at": now, "record.work.ready_at": now,
                        "record.work.retirement_credential_recovery": record_bson(&recovery)
                            .map_err(SandboxStoreError::Corrupt)?,
                    }},
                )
                .await
                .map_err(unavailable)?;
            if outcome.modified_count == 1 {
                self.sandbox_admitted.notify_one();
                return Ok(());
            }
            let Some(current) = self
                .sandboxes
                .find_one(doc! {"_id": sandbox.id.as_str(), "owner": owner.as_str()})
                .await
                .map_err(unavailable)?
            else {
                return Ok(());
            };
            row = current;
        }
        Err(SandboxStoreError::Conflict)
    }

    async fn legacy_credential_stop(
        &self,
        row: &Document,
        sandbox: &Sandbox,
    ) -> Result<bool, SandboxStoreError> {
        if !sandbox.retirement_retry_exhausted() {
            return Ok(false);
        }
        let last = row
            .get_i64("last_seq")
            .map_err(|_| SandboxStoreError::Conflict)?;
        let event = self
            .sandbox_events
            .find_one(doc! {
                "sandbox_id": sandbox.id.as_str(), "seq": last,
            })
            .await
            .map_err(unavailable)?;
        let event = match event.as_ref().map(read_event).transpose() {
            Ok(event) => event,
            Err(SandboxStoreError::Corrupt(_)) => {
                tracing::warn!("Retirement wake skipped an unreadable Sandbox failure event");
                return Ok(false);
            }
            Err(error) => return Err(error),
        };
        Ok(event.is_some_and(|event| {
            matches!(event.kind,
            SandboxEventKind::WorkStepFailed { step, failure }
                if step == sandbox.work.step
                    && (failure.class == "owner_reauthorization_required"
                        || (failure.class == "terminal_security"
                            && failure.detail == "credential authority was refused")))
        }))
    }
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn document_string<'a>(row: &'a Document, field: &str) -> Result<&'a str, SandboxStoreError> {
    row.get_str(field).map_err(|_| corrupt())
}

fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("retirement wake identity is invalid".into())
}
