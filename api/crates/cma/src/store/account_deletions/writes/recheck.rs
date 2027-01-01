//! Bounded rechecks of account erasure holds and atomic same-step rearm.
use super::*;
use mongodb::bson::Bson;
use tokio::time::Instant;

const SCAN_INTERVAL: Duration = Duration::from_secs(60);
const SCAN_LIMIT: i64 = 64;
const SCAN_BATCH: u32 = 16;

#[derive(Default)]
pub(in crate::store::account_deletions) struct RecheckScan {
    next: Option<Instant>,
    after: Option<Position>,
}

#[cfg(test)]
impl RecheckScan {
    pub(in crate::store) fn allow_next_scan(&mut self) {
        self.next = None;
    }
}

struct Position {
    ready_at: String,
    id: String,
}

pub(in crate::store::account_deletions) async fn recheck_due(
    store: &MongoAccountDeletionStore,
    now: &str,
) -> Result<(), AccountDeletionError> {
    let Ok(mut scan) = store.recheck_scan.try_lock() else {
        return Ok(());
    };
    let started = Instant::now();
    if scan.next.is_some_and(|next| next > started) {
        return Ok(());
    }
    scan.next = Some(started + SCAN_INTERVAL);
    let reason = doc! {
        "$or": [
            {"block.kind": {"$in": [
                "billing_settlement_pending", "home_not_final",
                "retirement_archive_hold", "sandbox_retirement_failed",
            ]}},
            {
                "block.kind": "object_store_refused",
                "block.reason": {"$in": ["unavailable", "rate_limited"]},
            },
        ]
    };
    let mut clauses = vec![
        doc! {
            "status": "blocked",
            "work.lease": Bson::Null,
            "_id": {"$type": "string"},
            "work": {"$type": "object", "$not": {"$type": "array"}},
            "work.ready_at": {"$type": "string", "$not": {"$type": "array"}, "$lte": now},
        },
        reason,
    ];
    if let Some(after) = &scan.after {
        clauses.push(doc! {
            "$or": [
                {"work.ready_at": {"$gt": &after.ready_at}},
                {"work.ready_at": &after.ready_at, "_id": {"$gt": &after.id}},
            ]
        });
    }
    let mut candidates = store
        .records
        .find(doc! {"$and": clauses})
        .sort(doc! {"work.ready_at": 1, "_id": 1})
        .batch_size(SCAN_BATCH)
        .limit(SCAN_LIMIT)
        .await
        .map_err(driver)?;
    let mut scanned = 0;
    while let Some(row) = candidates.try_next().await.map_err(driver)? {
        scanned += 1;
        if let (Ok(id), Ok(ready_at)) = (
            row.get_str("_id"),
            row.get_document("work")
                .and_then(|work| work.get_str("ready_at")),
        ) {
            scan.after = Some(Position {
                ready_at: ready_at.to_owned(),
                id: id.to_owned(),
            });
        }
        let candidate = match records::request_keys(&row).and_then(|_| read_record(row)) {
            Ok(record) => record,
            Err(_) => {
                tracing::warn!("skipping unreadable account deletion recheck");
                continue;
            }
        };
        match recheck_one(store, &candidate, now).await {
            Ok(()) | Err(AccountDeletionError::Conflict | AccountDeletionError::StaleFence) => {}
            Err(error) => tracing::warn!(%error, "could not recheck blocked account deletion"),
        }
    }
    if scanned < SCAN_LIMIT {
        // End of this pass. The next minute starts again at the first key.
        scan.after = None;
    }
    Ok(())
}

async fn recheck_one(
    store: &MongoAccountDeletionStore,
    candidate: &AccountDeletion,
    now: &str,
) -> Result<(), AccountDeletionError> {
    let mut session = store
        .database
        .client()
        .start_session()
        .await
        .map_err(driver)?;
    start_transaction(&mut session).await.map_err(driver)?;
    let transition = match prepare(store, candidate, now, &mut session).await {
        Ok(Some(transition)) => transition,
        Ok(None) => {
            session.abort_guarded().await.map_err(driver)?;
            return Ok(());
        }
        Err(error) => {
            let _ = session.abort_guarded().await;
            return Err(error);
        }
    };
    let RecheckTransition {
        deletion,
        events,
        checkpoint,
    } = transition;
    let write = once(
        store,
        Transition {
            deletion: &deletion,
            events: &events,
            expected: candidate.revision,
            claim_at: None,
            expected_lease_token: None,
            checkpoint: checkpoint.as_ref(),
        },
        &mut session,
    )
    .await;
    if let Err(error) = write {
        let _ = session.abort_guarded().await;
        return Err(match error {
            AttemptError::Domain(error) => error,
            AttemptError::Driver(error) => driver(error),
        });
    }
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => Ok(()),
        CommitOutcome::Retry(_) => Err(AccountDeletionError::Conflict),
        CommitOutcome::Unknown(_) => {
            if committed(store, &deletion, checkpoint.as_ref()).await? {
                Ok(())
            } else {
                Err(AccountDeletionError::RecoveryRequired)
            }
        }
        CommitOutcome::Failed(error) => Err(driver(error)),
    }
}

struct RecheckTransition {
    deletion: AccountDeletion,
    events: Vec<ErasureEvent>,
    checkpoint: Option<ErasureCheckpoint>,
}

async fn prepare(
    store: &MongoAccountDeletionStore,
    candidate: &AccountDeletion,
    now: &str,
    session: &mut mongodb::ClientSession,
) -> Result<Option<RecheckTransition>, AccountDeletionError> {
    let live = store
        .records
        .find_one(doc! {"_id": candidate.id.as_str()})
        .session(&mut *session)
        .await
        .map_err(driver)?
        .map(read_record)
        .transpose()?;
    if live.as_ref() != Some(candidate) {
        return Err(AccountDeletionError::Conflict);
    }
    let Some(reason) = candidate.block.as_ref() else {
        return Ok(None);
    };
    let Some(blocked_at) = blocked_event_at(store, candidate, reason, session).await? else {
        return Ok(None);
    };
    let observation =
        match candidate.blocked_recheck(&blocked_at, now, RetirementObservation::Unread)? {
            BlockedRecheck::ObserveRetirement(sandbox_id) => {
                observe_retirement(store, candidate, sandbox_id, session).await?
            }
            _ => RetirementObservation::Unread,
        };
    let mut deletion = candidate.clone();
    let (events, checkpoint) =
        match deletion.apply_blocked_recheck(&blocked_at, now, observation)? {
            BlockedRecheckUpdate::Unchanged => return Ok(None),
            BlockedRecheckUpdate::Deferred => (Vec::new(), None),
            BlockedRecheckUpdate::Rearmed(event) => (
                vec![event],
                prepare_checkpoint(store, candidate, session).await?,
            ),
        };
    Ok(Some(RecheckTransition {
        deletion,
        events,
        checkpoint,
    }))
}

async fn blocked_event_at(
    store: &MongoAccountDeletionStore,
    record: &AccountDeletion,
    reason: &ErasureBlock,
    session: &mut mongodb::ClientSession,
) -> Result<Option<String>, AccountDeletionError> {
    let id = format!("{}:{:020}", record.id, record.event_seq);
    let Some(mut row) = store
        .events
        .find_one(doc! {"_id": id})
        .session(session)
        .await
        .map_err(driver)?
    else {
        return Ok(None);
    };
    row.remove("_id");
    if row
        .remove("document_schema_version")
        .and_then(|version| version.as_i64())
        != Some(crate::store::schema::DOCUMENT_SCHEMA_VERSION)
    {
        return Ok(None);
    }
    row.remove("expire_at");
    let Ok(event) = mongodb::bson::deserialize_from_document::<ErasureEvent>(row) else {
        return Ok(None);
    };
    let expected = record.current_event(
        &event.at,
        ErasureEventKind::Blocked {
            reason: reason.clone(),
        },
    );
    Ok((event == expected).then_some(event.at))
}

async fn observe_retirement(
    store: &MongoAccountDeletionStore,
    record: &AccountDeletion,
    sandbox_id: &str,
    session: &mut mongodb::ClientSession,
) -> Result<RetirementObservation, AccountDeletionError> {
    use layer2_core::sandbox::SandboxStatus;

    let Some(owner) = &record.subject else {
        return Ok(RetirementObservation::StillBlocked);
    };
    let row = store
        .database
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": sandbox_id, "owner": owner.as_str()})
        .session(session)
        .await
        .map_err(driver)?;
    let observed = row
        .as_ref()
        .and_then(|row| crate::store::sandboxes::read_sandbox(row).ok());
    Ok(match observed {
        Some(sandbox)
            if sandbox.id.as_str() == sandbox_id
                && &sandbox.owner == owner
                && sandbox.status == SandboxStatus::Retired =>
        {
            RetirementObservation::Retired
        }
        _ => RetirementObservation::StillBlocked,
    })
}

async fn prepare_checkpoint(
    store: &MongoAccountDeletionStore,
    record: &AccountDeletion,
    session: &mut mongodb::ClientSession,
) -> Result<Option<ErasureCheckpoint>, AccountDeletionError> {
    if record.step != ErasureStep::EraseRecords {
        return Ok(None);
    }
    let Some(row) = store
        .database
        .collection::<Document>(PROGRESS)
        .find_one(doc! {"_id": record.id.as_str()})
        .session(session)
        .await
        .map_err(driver)?
    else {
        return Ok(None);
    };
    if !row
        .get_i64("receipt_revision")
        .ok()
        .and_then(|revision| u64::try_from(revision).ok())
        .is_some_and(|revision| revision <= record.revision)
    {
        return Err(AccountDeletionError::Invalid);
    }
    let checkpoint = row
        .get_str("checkpoint")
        .map_err(|_| AccountDeletionError::Invalid)?;
    crate::store::account_erasure::recheck_records_checkpoint(checkpoint).map(Some)
}
