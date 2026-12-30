use super::*;
use crate::store::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, CommitOutcome,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_account::erasure::{
    admit_erasure_revision, completion_readback_matches, progress_readback_matches,
    RevisionAdmission,
};
use cma_account::store_policy::{
    plan_receipt_readback, plan_receipt_readback_evidence, plan_receipt_write_evidence,
    receipt_lease_matches, receipt_lease_time, receipt_write_authority, ReceiptLeaseIdentity,
    ReceiptLeaseTime, ReceiptReadback, ReceiptReadbackEvidence, ReceiptWriteEvidence,
};

pub(super) async fn claim_due(
    store: &MongoAccountDeletionStore,
    holder: &str,
    now: &str,
    lease: Duration,
) -> Result<Option<AccountDeletion>, AccountDeletionError> {
    for _ in 0..8 {
        let mut cursor=store.records.find(doc!{
            "status":"running","work.ready_at":{"$lte":now},
            "$or":[{"work.lease":{"$exists":false}},{"work.lease":mongodb::bson::Bson::Null},{"work.lease.expires_at":{"$lte":now}}],
        }).sort(doc!{"work.ready_at":1,"_id":1}).await.map_err(driver)?;
        let mut candidate = None;
        while let Some(row) = cursor.try_next().await.map_err(driver)? {
            let record = records::request_keys(&row).and_then(|_| read_record(row));
            match record {
                Ok(record) => {
                    candidate = Some(record);
                    break;
                }
                Err(error) => tracing::warn!(%error, "skipping unreadable account deletion claim"),
            }
        }
        let Some(mut record) = candidate else {
            return Ok(None);
        };
        let expected = record.revision;
        record.claim(holder, now, lease)?;
        let event = record.started_event(now);
        match commit(
            store,
            record.clone(),
            vec![event],
            expected,
            Some(now),
            None,
            None,
        )
        .await
        {
            Ok(()) => return Ok(Some(record)),
            Err(AccountDeletionError::Conflict) => continue,
            Err(error) => return Err(error),
        }
    }
    Err(AccountDeletionError::Conflict)
}
pub(super) async fn commit(
    store: &MongoAccountDeletionStore,
    deletion: AccountDeletion,
    events: Vec<ErasureEvent>,
    expected: u64,
    claim_at: Option<&str>,
    expected_lease_token: Option<&str>,
    checkpoint: Option<&ErasureCheckpoint>,
) -> Result<(), AccountDeletionError> {
    for attempt in 0..8 {
        backoff(attempt, expected).await;
        let mut session = store
            .database
            .client()
            .start_session()
            .await
            .map_err(driver)?;
        if let Err(error) = start_transaction(&mut session).await {
            if is_transient(&error) {
                continue;
            }
            return Err(driver(error));
        }
        match once(
            store,
            Transition {
                deletion: &deletion,
                events: &events,
                expected,
                claim_at,
                expected_lease_token,
                checkpoint,
            },
            &mut session,
        )
        .await
        {
            Ok(()) => {}
            Err(AttemptError::Domain(error)) => {
                let _ = session.abort_guarded().await;
                return Err(error);
            }
            Err(AttemptError::Driver(error)) => {
                let _ = session.abort_guarded().await;
                if is_transient(&error) {
                    continue;
                }
                return Err(driver(error));
            }
        }
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => return Ok(()),
            CommitOutcome::Retry(_) => continue,
            CommitOutcome::Unknown(_) => return Err(AccountDeletionError::RecoveryRequired),
            CommitOutcome::Failed(error) => return Err(driver(error)),
        }
    }
    Err(AccountDeletionError::Conflict)
}
/// One receipt transition and the authority it was computed under.
struct Transition<'a> {
    deletion: &'a AccountDeletion,
    events: &'a [ErasureEvent],
    expected: u64,
    claim_at: Option<&'a str>,
    expected_lease_token: Option<&'a str>,
    checkpoint: Option<&'a ErasureCheckpoint>,
}
async fn once(
    store: &MongoAccountDeletionStore,
    transition: Transition<'_>,
    session: &mut mongodb::ClientSession,
) -> Result<(), AttemptError> {
    let Transition {
        deletion,
        events,
        expected,
        claim_at,
        expected_lease_token,
        checkpoint,
    } = transition;
    let row = store
        .records
        .find_one(doc! {"_id":deletion.id.as_str()})
        .session(&mut *session)
        .await
        .map_err(AttemptError::Driver)?
        .ok_or(AttemptError::Domain(AccountDeletionError::NotFound))?;
    let old = read_record(row.clone()).map_err(AttemptError::Domain)?;
    let claimed = claim_at.is_some();
    match admit_erasure_revision(
        old.revision,
        expected,
        deletion.revision,
        old.work.next_fence,
        deletion.work.next_fence,
        claim_at.map(|at| old.is_due(at)),
    ) {
        RevisionAdmission::Allowed => {}
        RevisionAdmission::Conflict => {
            return Err(AttemptError::Domain(AccountDeletionError::Conflict));
        }
        RevisionAdmission::Invalid => {
            return Err(AttemptError::Domain(AccountDeletionError::Invalid));
        }
    }
    let old_lease_token = old.work.lease.as_ref().map(|lease| lease.token.as_str());
    if !receipt_write_authority(claimed, old_lease_token, expected_lease_token) {
        return Err(AttemptError::Domain(AccountDeletionError::StaleFence));
    }
    // A leased transition needs live authority: a Running receipt whose lease
    // has not expired, even when no successor has claimed it yet.
    let now = layer2_core::now_rfc3339();
    let live = !claimed && expected_lease_token.is_some();
    if live
        && receipt_lease_time(
            old.status == AccountDeletionStatus::Running,
            Some(
                old.work
                    .lease
                    .as_ref()
                    .is_some_and(|lease| now.as_str() < lease.expires_at.as_str()),
            ),
        ) != ReceiptLeaseTime::Live
    {
        return Err(AttemptError::Domain(AccountDeletionError::StaleFence));
    }
    if !claimed
        && !receipt_lease_matches(
            expected_lease_token,
            old.work.lease.as_ref().map(|old| old.fence),
            deletion
                .work
                .lease
                .as_ref()
                .map(|lease| ReceiptLeaseIdentity {
                    token: &lease.token,
                    fence: lease.fence,
                }),
        )
    {
        return Err(AttemptError::Domain(AccountDeletionError::StaleFence));
    }
    if !deletion.event_sequence_matches(old.event_seq, events) {
        return Err(AttemptError::Domain(AccountDeletionError::Invalid));
    }
    let keys = records::request_keys(&row).map_err(AttemptError::Domain)?;
    let mut filter = doc! {"_id":deletion.id.as_str(),"revision":i64::try_from(expected).map_err(|_|AttemptError::Domain(AccountDeletionError::Invalid))?,"work.next_fence":i64::try_from(old.work.next_fence).map_err(|_|AttemptError::Domain(AccountDeletionError::Invalid))?};
    let held_token = if claimed {
        old_lease_token
    } else {
        expected_lease_token
    };
    if let Some(token) = held_token {
        filter.insert("work.lease.token", token);
    } else {
        filter.insert("work.lease", mongodb::bson::Bson::Null);
    }
    if live {
        // Bound at the contested write itself: Mongo's own execution time
        // must still be inside the lease, on the step this transition left.
        filter.insert("status", "running");
        filter.insert(
            "step",
            mongodb::bson::serialize_to_bson(&old.step)
                .map_err(|_| AttemptError::Domain(AccountDeletionError::Invalid))?,
        );
        filter.insert(
            "$expr",
            doc! {"$gt": [
                {"$dateFromString": {"dateString": "$work.lease.expires_at"}},
                "$$NOW",
            ]},
        );
    }
    let result = store
        .records
        .replace_one(
            filter,
            record_document(deletion, &keys).map_err(AttemptError::Domain)?,
        )
        .session(&mut *session)
        .await
        .map_err(AttemptError::Driver)?;
    if result.matched_count != 1 {
        return Err(AttemptError::Domain(AccountDeletionError::Conflict));
    }
    if !events.is_empty() {
        let rows = events
            .iter()
            .map(|event| event_document(event, deletion.expire_at.as_deref()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(AttemptError::Domain)?;
        store
            .events
            .insert_many(rows)
            .session(&mut *session)
            .await
            .map_err(AttemptError::Driver)?;
    }
    if let Some(expiry) = &deletion.expire_at {
        store
            .events
            .update_many(
                doc! {"deletion_id":deletion.id.as_str()},
                doc! {"$set":{"expire_at":records::date(expiry).map_err(AttemptError::Domain)?}},
            )
            .session(&mut *session)
            .await
            .map_err(AttemptError::Driver)?;
    }
    progress(store, deletion, checkpoint, expected_lease_token, session).await
}
/// Effect progress shares the receipt transition's transaction: a running
/// checkpoint is bound to the revision, fence and token of the transition just
/// written, and the completing transition turns it into identity-free evidence.
async fn progress(
    store: &MongoAccountDeletionStore,
    deletion: &AccountDeletion,
    checkpoint: Option<&ErasureCheckpoint>,
    token: Option<&str>,
    session: &mut mongodb::ClientSession,
) -> Result<(), AttemptError> {
    let id = deletion.id.as_str();
    let progress = store.database.collection::<Document>(PROGRESS);
    let write = plan_receipt_write_evidence(
        deletion.status == AccountDeletionStatus::Completed,
        checkpoint,
        deletion.completed_at.as_deref(),
    );
    let checkpoint = match write {
        ReceiptWriteEvidence::ValidateCompletion {
            checkpoint: evidence,
            committed_at,
        } => {
            evidence
                .validate_completion(id, committed_at)
                .map_err(AttemptError::Domain)?;
            let proof = completion_sha256(id, committed_at, &evidence.0);
            store
                .database
                .collection::<Document>(DRAIN_EVIDENCE)
                .insert_one(doc! {
                    "_id": id, "evidence": &evidence.0,
                    "committed_at": committed_at, COMPLETION_SHA256: proof,
                    "published": false, "claim": mongodb::bson::Bson::Null,
                })
                .session(&mut *session)
                .await
                .map_err(AttemptError::Driver)?;
            progress
                .delete_one(doc! {"_id": id})
                .session(&mut *session)
                .await
                .map_err(AttemptError::Driver)?;
            return Ok(());
        }
        ReceiptWriteEvidence::InvalidCompletion => {
            return Err(AttemptError::Domain(AccountDeletionError::Invalid));
        }
        ReceiptWriteEvidence::NoCheckpoint => return Ok(()),
        ReceiptWriteEvidence::SaveProgress(checkpoint) => checkpoint,
    };
    let invalid = |_| AttemptError::Domain(AccountDeletionError::Invalid);
    // A checkpointed transition releases the lease; the claim that wrote it
    // holds the fence just below the next one.
    let fence = i64::try_from(deletion.work.next_fence.saturating_sub(1)).map_err(invalid)?;
    let revision = i64::try_from(deletion.revision).map_err(invalid)?;
    progress
        .replace_one(
            doc! {"_id": id},
            doc! {
                "_id": id, "receipt_revision": revision, "fence": fence,
                "token": token, "checkpoint": &checkpoint.0,
            },
        )
        .upsert(true)
        .session(session)
        .await
        .map_err(AttemptError::Driver)?;
    Ok(())
}
/// After an uncertain commit, whether the intended transition and the
/// progress or evidence it carried are exactly the majority-durable state.
pub(super) async fn committed(
    store: &MongoAccountDeletionStore,
    intended: &AccountDeletion,
    checkpoint: Option<&ErasureCheckpoint>,
) -> Result<bool, AccountDeletionError> {
    use mongodb::options::ReadConcern;
    let id = intended.id.as_str();
    let evidence = plan_receipt_readback_evidence(
        intended.status == AccountDeletionStatus::Completed,
        checkpoint,
        intended.completed_at.as_deref(),
    );
    // A different record or absent evidence row still resolves to false even
    // when the intended completion time is missing.
    let (checkpoint, completion_time) = match evidence {
        ReceiptReadbackEvidence::Ordinary(checkpoint) => (checkpoint, None),
        ReceiptReadbackEvidence::Completed {
            checkpoint,
            committed_at,
        } => (Some(checkpoint), Some(Some(committed_at))),
        ReceiptReadbackEvidence::MissingCompletionTime(checkpoint) => {
            (Some(checkpoint), Some(None))
        }
        ReceiptReadbackEvidence::MissingCheckpoint => return Err(AccountDeletionError::Invalid),
    };
    let current = store
        .records
        .find_one(doc! {"_id": id})
        .read_concern(ReadConcern::majority())
        .await
        .map_err(driver)?
        .map(read_record)
        .transpose()?;
    let checkpoint = match plan_receipt_readback(current.as_ref() == Some(intended), checkpoint) {
        ReceiptReadback::Different => return Ok(false),
        ReceiptReadback::ExactWithoutProgress => return Ok(true),
        ReceiptReadback::ReadProgress(checkpoint) => checkpoint,
    };
    let (collection, field) = if completion_time.is_some() {
        (DRAIN_EVIDENCE, "evidence")
    } else {
        (PROGRESS, "checkpoint")
    };
    let row = store
        .database
        .collection::<Document>(collection)
        .find_one(doc! {"_id": id})
        .read_concern(ReadConcern::majority())
        .await
        .map_err(driver)?;
    let Some(row) = row else {
        return Ok(false);
    };
    let saved = row
        .get_str(field)
        .map_err(|_| AccountDeletionError::Invalid)?;
    if let Some(completion_time) = completion_time {
        let committed = row
            .get_str("committed_at")
            .map_err(|_| AccountDeletionError::Invalid)?;
        ErasureCheckpoint(saved.to_owned()).validate_completion(id, committed)?;
        let intended_at = completion_time.ok_or(AccountDeletionError::Invalid)?;
        checkpoint.validate_completion(id, intended_at)?;
        if !row
            .get_str(COMPLETION_SHA256)
            .is_ok_and(|proof| proof == completion_sha256(id, committed, saved))
        {
            return Err(AccountDeletionError::Invalid);
        }
        return Ok(completion_readback_matches(
            intended_at,
            committed,
            &checkpoint.0,
            saved,
        ));
    }
    let revision = row
        .get_i64("receipt_revision")
        .map_err(|_| AccountDeletionError::Invalid)?;
    let revision = u64::try_from(revision).map_err(|_| AccountDeletionError::Invalid)?;
    Ok(progress_readback_matches(
        intended.revision,
        revision,
        &checkpoint.0,
        saved,
    ))
}
enum AttemptError {
    Domain(AccountDeletionError),
    Driver(mongodb::error::Error),
}
