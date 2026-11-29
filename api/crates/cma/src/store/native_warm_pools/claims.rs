//! Validate each due target before changing its lease.
use super::*;
use crate::store::sandbox_mongo::is_transient;
use crate::store::{commit_transaction, transaction_terminal::GuardedTerminal as _, CommitOutcome};
use mongodb::options::{ReadConcern, WriteConcern};

impl MongoNativeWarmPools {
    pub(super) async fn claim_matching(
        &self,
        id: Option<&str>,
        include_retiring: bool,
    ) -> Result<Option<PoolTarget>, WarmPoolError> {
        let now = DateTime::now();
        let mut filter = self.scope();
        filter.extend(
            doc! {"retired":{"$ne":true},"lease_until":{"$lte":now},"reconcile_after":{"$lte":now}},
        );
        if let Some(id) = id {
            filter.insert("_id", id);
        }
        if !include_retiring {
            filter.insert("retiring", doc! {"$ne":true});
        }
        let lease = uuid::Uuid::new_v4().to_string();
        let lease_until = DateTime::from_millis(now.timestamp_millis() + 60_000);
        let update = doc! {"$set": {"lease": &lease, "lease_until": lease_until}};
        if self.startup_document_containment {
            return self
                .claim_decodable(filter, update, lease, lease_until)
                .await;
        }
        self.targets
            .find_one_and_update(filter, update)
            .sort(doc! {"reconcile_after":1,"_id":1})
            .return_document(ReturnDocument::After)
            .await
            .map_err(|_| WarmPoolError::Unavailable)?
            .map(validate)
            .transpose()
    }

    async fn claim_decodable(
        &self,
        filter: Document,
        update: Document,
        lease: String,
        lease_until: DateTime,
    ) -> Result<Option<PoolTarget>, WarmPoolError> {
        let rows = self.targets.clone_with_type::<Document>();
        let mut due = rows
            .find(filter.clone())
            .sort(doc! {"reconcile_after":1,"_id":1})
            .limit(MAX_TARGETS + 1)
            .await
            .map_err(|_| WarmPoolError::Unavailable)?;
        let mut scanned = 0;
        while let Some(row) = due
            .try_next()
            .await
            .map_err(|_| WarmPoolError::Unavailable)?
        {
            scanned += 1;
            if scanned > MAX_TARGETS {
                return Err(WarmPoolError::Unavailable);
            }
            let Ok(mut target) = decode_target(&row) else {
                crate::store::schema::log_held_document(COLLECTION, row.get("_id"));
                continue;
            };
            let mut exact = filter.clone();
            exact.insert("_id", &target.id);
            if claim_inspected(&rows, exact, &row, &update).await? {
                target.lease = Some(lease);
                target.lease_until = lease_until;
                return Ok(Some(target));
            }
        }
        Ok(None)
    }
}

/// Compare the inspected BSON inside the transaction, then let Mongo fence
/// the write against edits that did not advance the application revision.
async fn claim_inspected(
    rows: &Collection<Document>,
    exact: Document,
    inspected: &Document,
    update: &Document,
) -> Result<bool, WarmPoolError> {
    let mut session = rows
        .client()
        .start_session()
        .await
        .map_err(|_| WarmPoolError::Unavailable)?;
    session
        .start_transaction()
        .read_concern(ReadConcern::snapshot())
        .write_concern(WriteConcern::majority())
        .await
        .map_err(|_| WarmPoolError::Unavailable)?;
    let result: mongodb::error::Result<bool> = async {
        let current = rows.find_one(exact.clone()).session(&mut session).await?;
        if current.as_ref() != Some(inspected) {
            return Ok(false);
        }
        Ok(rows
            .update_one(exact, update.clone())
            .session(&mut session)
            .await?
            .matched_count
            == 1)
    }
    .await;
    match result {
        Ok(true) => match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(true),
            CommitOutcome::Retry(_) => Ok(false),
            CommitOutcome::Unknown(_) | CommitOutcome::Failed(_) => Err(WarmPoolError::Unavailable),
        },
        other => {
            session
                .abort_guarded()
                .await
                .map_err(|_| WarmPoolError::Unavailable)?;
            match other {
                Ok(false) => Ok(false),
                Err(error) if is_transient(&error) => Ok(false),
                _ => Err(WarmPoolError::Unavailable),
            }
        }
    }
}
