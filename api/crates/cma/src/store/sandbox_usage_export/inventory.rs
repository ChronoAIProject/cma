use super::super::sandbox_events::TransactionEventError;
use super::super::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, start_transaction, CommitOutcome,
    TRANSACTION_ATTEMPTS,
};
use super::*;
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_usage::usage_export::inventory_records::{
    inventory_advance, inventory_limit, read_inventory,
};
use mongodb::ClientSession;

impl CaptureStore {
    pub(super) async fn baseline(
        &self,
        store: &MongoSandboxStore,
        at: &str,
        limit: usize,
    ) -> Result<(), SandboxStoreError> {
        if !inventory_limit(limit) {
            return Err(corrupt());
        }
        for attempt in 0..TRANSACTION_ATTEMPTS {
            retry_delay(attempt).await;
            let mut session = self.client.start_session().await.map_err(unavailable)?;
            start_transaction(&mut session).await.map_err(unavailable)?;
            if let Err(error) = self.baseline_in(store, &mut session, at, limit).await {
                let _ = session.abort_guarded().await;
                match error {
                    TransactionEventError::Driver(error)
                        if is_transient(&error) || is_duplicate_key(&error) =>
                    {
                        continue
                    }
                    TransactionEventError::Driver(error) => return Err(unavailable(error)),
                    TransactionEventError::Domain(error) => return Err(error),
                }
            }
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => return Ok(()),
                CommitOutcome::Retry(_) => continue,
                CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                    return Err(unavailable(error));
                }
            }
        }
        Err(SandboxStoreError::Conflict)
    }

    async fn baseline_in(
        &self,
        store: &MongoSandboxStore,
        session: &mut ClientSession,
        at: &str,
        limit: usize,
    ) -> Result<(), TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        let rows = self.collection(INVENTORY);
        let saved = rows
            .find_one(doc! {"_id":&self.config.namespace})
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        let mut scan = saved.clone().unwrap_or_else(|| {
            doc! {
                "_id":&self.config.namespace,"document_schema_version":1_i64,
                "owner_issuer":&self.config.owner_issuer,"started_at":at,
                "after":"","registered":0_i64,"owner_kind_unresolved":0_i64,"complete":false,
            }
        });
        let Some((cursor, mut count)) = read_inventory(&scan, &self.config.owner_issuer)
            .map_err(evidence_error)
            .map_err(Domain)?
        else {
            return Ok(());
        };
        let mut after = cursor.to_owned();
        for _ in 0..limit {
            let Some(parent) = store
                .sandboxes
                .find_one(doc! {"_id":{"$gt":&after}})
                .sort(doc! {"_id":1})
                .session(&mut *session)
                .await
                .map_err(Driver)?
            else {
                scan.insert("complete", true);
                scan.insert("completed_at", at);
                break;
            };
            let id = parent.get_str("_id").map_err(|_| Domain(corrupt()))?;
            super::super::sandbox_usage::checkpoint::checkpoint(store, session, id, at, false)
                .await?;
            // The checkpoint and this cursor commit together. A failed capture
            // cannot make the scan claim that the source has been registered.
            let stream_retained = self
                .collection(STREAMS)
                .find_one(doc! {"namespace":&self.config.namespace,"sandbox_id":id})
                .session(&mut *session)
                .await
                .map_err(Driver)?
                .is_some();
            count = inventory_advance(count, stream_retained)
                .map_err(evidence_error)
                .map_err(Domain)?;
            after = id.into();
        }
        scan.insert("after", after);
        scan.insert("registered", count);
        scan.insert("owner_kind_unresolved", count);
        if saved.is_some() {
            rows.replace_one(doc! {"_id":&self.config.namespace}, scan)
                .session(&mut *session)
                .await
                .map_err(Driver)?;
        } else {
            rows.insert_one(scan)
                .session(&mut *session)
                .await
                .map_err(Driver)?;
        }
        Ok(())
    }
}
