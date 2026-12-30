use super::*;
use cma_usage::usage_export::completeness::{
    outcome_id, plan_outcome, retry_bounds, retry_id, RetryUpdate,
};
use mongodb::bson::DateTime;

impl CaptureStore {
    pub(in crate::store::sandbox_usage_export) async fn record_outcome(
        &self,
        session: &mut ClientSession,
        source: &str,
        minute: u64,
        basis: Basis,
        outcome: MinuteOutcome,
    ) -> Result<(), TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        let id = outcome_id(&self.config.namespace, source, minute, basis);
        let rows = self.collection(INVENTORY);
        let previous = rows
            .find_one(doc! {"_id":&id})
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        let previous_attempts = previous
            .as_ref()
            .and_then(|row| row.get_i64("attempts").ok());
        let (outcome_row, retry) = plan_outcome(
            &id,
            minute,
            basis,
            outcome,
            previous_attempts,
            DateTime::now(),
        )
        .map_err(evidence_error)
        .map_err(Domain)?;
        rows.replace_one(doc! {"_id":id}, outcome_row)
            .upsert(previous.is_none())
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        match retry {
            RetryUpdate::Leave => {}
            RetryUpdate::Schedule(delay) => {
                let id = retry_id(&self.config.namespace, source, minute);
                rows.update_one(doc! {"_id":&id},doc! {"$set":{"document_schema_version":1_i64,"minute":number(minute).map_err(Domain)?,"due_at":DateTime::from_millis(DateTime::now().timestamp_millis()+delay*1000)}})
                    .upsert(true).session(&mut *session).await.map_err(Driver)?;
            }
            RetryUpdate::Clear => {
                let id = retry_id(&self.config.namespace, source, minute);
                rows.delete_one(doc! {"_id":id})
                    .session(&mut *session)
                    .await
                    .map_err(Driver)?;
            }
        }
        Ok(())
    }

    pub(super) async fn due_allocated_retry(
        &self,
        session: &mut ClientSession,
        source: &str,
    ) -> Result<Option<u64>, TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        let (lower, upper) = retry_bounds(&self.config.namespace, source);
        let row = self
            .collection(INVENTORY)
            .find_one(doc! {"_id":{"$gte":lower,"$lt":upper},"due_at":{"$lte":DateTime::now()}})
            .sort(doc! {"_id":1})
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        row.map(|row| {
            row.get_i64("minute")
                .map_err(|_| Domain(corrupt()))
                .and_then(|minute| u64::try_from(minute).map_err(|_| Domain(corrupt())))
        })
        .transpose()
    }
}
