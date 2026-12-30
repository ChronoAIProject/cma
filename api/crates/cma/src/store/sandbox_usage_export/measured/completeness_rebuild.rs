//! A correction may concern a minute outside the ordinary replay horizon.
use super::{freeze::Manifest, *};
use crate::store::sandbox_usage_export::completeness::MinuteOutcome;
use cma_usage::completeness_contract::Basis;
use cma_usage::usage_export::measured::completeness_rebuild::{
    due_filter, due_target, head_allows, outcome_delay, read_manifest, rebuild_key, retry_fields,
};
use mongodb::{bson::DateTime, ClientSession};

impl CaptureStore {
    // formal: blocked — MongoDB executes the outcome write before applying the queue update. outcome_delay proves when to retry and retry_fields prepares the signed record. | measured_usage::measured_rebuild_preserves_retained_authority
    pub(super) async fn record_measured_completeness(
        &self,
        session: &mut ClientSession,
        stream: &MeasuredStream,
        minute: u64,
        head: &FactHead,
        outcome: MinuteOutcome,
    ) -> Result<(), TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        self.record_outcome(
            session,
            &stream.source_stream,
            minute,
            Basis::Measured,
            outcome,
        )
        .await?;
        let id = rebuild_key(&stream.namespace, &stream.source_stream, minute);
        let collection = self.collection(INVENTORY);
        if let Some(delay) = outcome_delay(outcome) {
            let mut fields = retry_fields(&stream.source_stream, minute, head)
                .map_err(format_error)
                .map_err(Domain)?;
            fields.insert(
                "due_at",
                DateTime::from_millis(DateTime::now().timestamp_millis() + delay),
            );
            collection
                .update_one(doc! {"_id":&id}, doc! {"$set":fields})
                .upsert(true)
                .session(&mut *session)
                .await
                .map_err(Driver)?;
        } else {
            collection
                .delete_one(doc! {"_id":id})
                .session(&mut *session)
                .await
                .map_err(Driver)?;
        }
        Ok(())
    }

    // formal: blocked — MongoDB cursor and lease operations supply the due row and transaction. due_target validates the coordinates through rebuild_minute. | measured_usage::measured_rebuild_preserves_retained_authority
    pub(crate) async fn rebuild_measured_completeness(&self) -> Result<(), SandboxStoreError> {
        if !self.completeness_enabled() {
            return Ok(());
        }
        let Some(row) = self
            .collection(INVENTORY)
            .find_one(due_filter(&self.config.namespace, DateTime::now()))
            .sort(doc! {"_id":1})
            .await
            .map_err(unavailable)?
        else {
            return Ok(());
        };
        let (source, minute, id) =
            due_target(&self.config.namespace, &row).map_err(format_error)?;
        let Some(lease) = self
            .claim_measured(&keys::stream(&self.config.namespace, &source))
            .await?
        else {
            self.collection(INVENTORY).update_one(doc! {"_id":&id,"due_at":{"$lte":DateTime::now()}},doc! {"$set":{"due_at":DateTime::from_millis(DateTime::now().timestamp_millis()+30_000)}}).await.map_err(unavailable)?;
            return Ok(());
        };
        let result = transaction::run(
            self,
            (self, &lease, minute),
            |&(store, lease, minute), session| {
                Box::pin(async move { store.rebuild_measured_in(session, lease, minute).await })
            },
        )
        .await;
        let release = self.release_measured(&lease).await;
        result.and(release)
    }

    // formal: blocked — MongoDB reads the current fence, hold and retained bytes in one session. rebuild_head_allows and rebuild_manifest_matches prove retained authority. | measured_usage::measured_rebuild_preserves_retained_authority
    async fn rebuild_measured_in(
        &self,
        session: &mut ClientSession,
        lease: &MeasuredLease,
        minute: u64,
    ) -> Result<(), TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        self.fence_measured(session, lease).await?;
        let stream = &lease.stream;
        let id = rebuild_key(&stream.namespace, &stream.source_stream, minute);
        let Some(rebuild) = self
            .collection(INVENTORY)
            .find_one(doc! {"_id":&id})
            .session(&mut *session)
            .await
            .map_err(Driver)?
        else {
            return Ok(());
        };
        let queued: FactHead = mongodb::bson::deserialize_from_bson(
            rebuild
                .get("head")
                .cloned()
                .ok_or_else(|| Domain(corrupt()))?,
        )
        .map_err(|_| Domain(corrupt()))?;
        let head: FactHead = self
            .collection(INVENTORY)
            .find_one(doc! {"_id":keys::id(&keys::head(&stream.id,minute))})
            .session(&mut *session)
            .await
            .map_err(Driver)?
            .as_ref()
            .map(decode)
            .transpose()
            .map_err(Domain)?
            .ok_or_else(|| Domain(corrupt()))?;
        if !head_allows(&queued, &head) {
            return Err(Domain(corrupt()));
        }
        // A retained fact survives an unsuccessful refresh. Its original
        // manifest cannot clear a newer authoritative minute hold.
        if self
            .collection(INVENTORY)
            .find_one(doc! {"_id":keys::id(&keys::hold(&stream.id, minute))})
            .session(&mut *session)
            .await
            .map_err(Driver)?
            .is_some()
        {
            return self
                .record_measured_completeness(
                    session,
                    stream,
                    minute,
                    &head,
                    MinuteOutcome::Retry("refresh_hold_pending"),
                )
                .await;
        }
        let row = self
            .collection(EVIDENCE)
            .find_one(doc! {"_id":format!("measured:{}:{}",stream.id,head.evidence_id)})
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        let Some(row) = row else {
            return self
                .record_measured_completeness(
                    session,
                    stream,
                    minute,
                    &head,
                    MinuteOutcome::Retry("retained_manifest_pending"),
                )
                .await;
        };
        let bytes = row
            .get_binary_generic("manifest")
            .map_err(|_| Domain(corrupt()))?;
        let manifest: Manifest = read_manifest(stream, minute, &head, bytes)
            .map_err(format_error)
            .map_err(Domain)?;
        let outcome = self
            .stage_measured_completeness(session, stream, &manifest, &head)
            .await?;
        self.record_measured_completeness(session, stream, minute, &head, outcome)
            .await
    }
}
