use super::*;
use cma_usage::completeness_outcomes::{outcome_write, RetryWrite, StoredAttempt};
use mongodb::bson::DateTime;

fn prefix(namespace: &str, stream: &str) -> String {
    format!("{}/{stream}/", hash(namespace.as_bytes()))
}

fn outcome_key(namespace: &str, stream: &str, minute: u64, basis: Basis) -> Document {
    doc! {"usage_completeness_outcome_v1":format!("{}{minute:016x}/{basis:?}",prefix(namespace,stream))}
}

fn retry_key(namespace: &str, stream: &str, minute: u64) -> Document {
    doc! {"usage_completeness_retry_v1":format!("{}{minute:016x}",prefix(namespace,stream))}
}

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
        let id = outcome_key(&self.config.namespace, source, minute, basis);
        let rows = self.collection(INVENTORY);
        let previous = rows
            .find_one(doc! {"_id":&id})
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        let previous = match previous {
            Some(row) => StoredAttempt::Row(row.get_i64("attempts").ok()),
            None => StoredAttempt::NoRow,
        };
        let plan = outcome_write(previous, basis, outcome).ok_or_else(|| Domain(corrupt()))?;
        rows.replace_one(doc! {"_id":&id},doc! {"_id":id,"document_schema_version":1_i64,"status":plan.status,"reason":plan.reason,"attempts":plan.attempts,"minute":number(minute).map_err(Domain)?,"updated_at":DateTime::now()})
            .upsert(plan.upsert).session(&mut *session).await.map_err(Driver)?;
        match plan.retry {
            RetryWrite::Leave => {}
            RetryWrite::Schedule { delay_seconds } => {
                let id = retry_key(&self.config.namespace, source, minute);
                rows.update_one(doc! {"_id":&id},doc! {"$set":{"document_schema_version":1_i64,"minute":number(minute).map_err(Domain)?,"due_at":DateTime::from_millis(DateTime::now().timestamp_millis()+delay_seconds*1000)}})
                    .upsert(true).session(&mut *session).await.map_err(Driver)?;
            }
            RetryWrite::Delete => {
                let id = retry_key(&self.config.namespace, source, minute);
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
        let prefix = prefix(&self.config.namespace, source);
        let upper = format!("{}0", prefix.trim_end_matches('/'));
        let row=self.collection(INVENTORY).find_one(doc! {"_id":{"$gte":{"usage_completeness_retry_v1":prefix},"$lt":{"usage_completeness_retry_v1":upper}},"due_at":{"$lte":DateTime::now()}})
            .sort(doc! {"_id":1}).session(&mut *session).await.map_err(Driver)?;
        row.map(|row| {
            row.get_i64("minute")
                .map_err(|_| Domain(corrupt()))
                .and_then(|minute| u64::try_from(minute).map_err(|_| Domain(corrupt())))
        })
        .transpose()
    }
}
