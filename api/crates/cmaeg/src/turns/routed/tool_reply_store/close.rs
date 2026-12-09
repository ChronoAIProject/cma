use super::*;
use crate::records::RecordError;
use cmaeg_core::{ids::RecordId, seal::seal_interaction};

impl ReplyStore {
    pub(super) async fn save(&self, record: &Record) -> Result<u64, ExecutionError> {
        self.save_with_partition(record, &self.1).await
    }

    pub(super) async fn save_with_partition(
        &self,
        record: &Record,
        partition: &Option<PartitionLease>,
    ) -> Result<u64, ExecutionError> {
        let expected = (record.version > 0).then_some(record.version);
        if self.0.partitions.is_none() && partition.is_none() {
            self.0
                .write_direct(
                    &record.id,
                    &record.owner,
                    record.retained_until,
                    record,
                    expected,
                )
                .await
        } else {
            self.0
                .write_fenced(
                    partition,
                    &record.id,
                    &record.owner,
                    record.retained_until,
                    record,
                    expected,
                )
                .await
        }
    }

    /// Closing must exclude late admissions without discarding a durable tool receipt.
    pub async fn close(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
    ) -> Result<ToolReplyStatus, ExecutionError> {
        if self.0.partitions.is_none()
            && self.1.is_none()
            && self.0.whatsapp_flow_cards.is_none()
            && self.insert_closed(plan, target).await?
        {
            return Ok(ToolReplyStatus::None);
        }
        let mut record = self.load_reconciled(plan, target).await?;
        if let Some(status) = self.unsettled(&record) {
            return Ok(status);
        }
        if !record.closed {
            record.closed = true;
            self.save(&record).await?;
        }
        Ok(if record.confirmed_tool {
            ToolReplyStatus::Confirmed
        } else {
            ToolReplyStatus::None
        })
    }

    async fn insert_closed(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
    ) -> Result<bool, ExecutionError> {
        let mut expected = self.empty(plan, target)?;
        expected.closed = true;
        let plaintext = serde_json::to_vec(&expected).map_err(|_| ExecutionError::Invalid)?;
        let blob = seal_interaction(&self.0.keys, &expected.id, &plaintext)
            .map_err(|_| ExecutionError::Unavailable)?;
        match self
            .0
            .records
            .put_expiring(
                &RecordId::new(&expected.id).map_err(|_| ExecutionError::Invalid)?,
                &expected.owner,
                &blob,
                None,
                Some(expected.retained_until),
            )
            .await
        {
            Ok(1) => Ok(true),
            Ok(_) => Err(ExecutionError::Corrupt),
            Err(RecordError::Conflict { .. }) => Ok(false),
            Err(RecordError::Unavailable(_) | RecordError::Malformed(_)) => {
                let record = self
                    .0
                    .read_record(&expected.id)
                    .await
                    .map_err(|_| ExecutionError::Uncertain)?
                    .ok_or(ExecutionError::Uncertain)?;
                let stored: Record = self
                    .0
                    .decode_record(&expected.id, &record)
                    .map_err(|_| ExecutionError::Uncertain)?;
                if record.version != 1 || stored != expected {
                    return Err(ExecutionError::LostLease);
                }
                Ok(true)
            }
            Err(_) => Err(ExecutionError::Unavailable),
        }
    }
}

#[cfg(test)]
mod tests;
