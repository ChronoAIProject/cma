//! Reuse authenticated decoding only when a fresh read returns the exact same record.
use super::{Journal, Lease, TargetState};
use crate::turns::routed::ExecutionError;
use cmaeg_core::seal::MasterKeyRing;
use std::sync::Arc;

pub(in crate::turns::routed) struct VerifiedState {
    state: TargetState,
    blob: Vec<u8>,
    keys: Arc<MasterKeyRing>,
}

impl VerifiedState {
    pub(super) fn new(state: &TargetState, blob: Vec<u8>, keys: Arc<MasterKeyRing>) -> Self {
        Self {
            state: state.clone(),
            blob,
            keys,
        }
    }
}

impl Journal {
    pub(super) async fn write_state(
        &self,
        partition: &Option<crate::replicas::partition::PartitionLease>,
        state: &mut TargetState,
        expected: Option<u64>,
    ) -> Result<Option<VerifiedState>, ExecutionError> {
        if self.partitions.is_none() && partition.is_none() {
            let (version, blob) = self.write_target_state_receipt(state, expected).await?;
            state.version = version;
            Ok(Some(VerifiedState {
                state: state.clone(),
                blob,
                keys: self.keys.clone(),
            }))
        } else {
            state.version = self
                .write_fenced(
                    partition,
                    &state.id,
                    &state.owner,
                    state.retained_until,
                    state,
                    expected,
                )
                .await?;
            Ok(None)
        }
    }

    pub async fn guard(&self, lease: &Lease) -> Result<(), ExecutionError> {
        self.guard_partition(&lease.partition).await?;
        let now = (self.clock)();
        if lease.state.retained_until <= now {
            return Err(ExecutionError::Expired);
        }
        if lease.state.ownership.until <= now {
            return Err(ExecutionError::LostLease);
        }
        let Some(record) = self.read_record(&lease.state.id).await? else {
            return Err(ExecutionError::LostLease);
        };
        let verified = lease
            .verified
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|proof| {
                record.version == lease.state.version
                    && proof.state == lease.state
                    && proof.blob == record.blob
                    && Arc::ptr_eq(&proof.keys, &self.keys)
            });
        if !verified {
            let mut stored: TargetState = self.decode_record(&lease.state.id, &record)?;
            stored.version = record.version;
            if stored != lease.state {
                return Err(ExecutionError::LostLease);
            }
        }
        // A matching read does not extend the captured ownership deadline.
        if lease.state.ownership.until <= (self.clock)() {
            return Err(ExecutionError::LostLease);
        }
        if !verified {
            *lease.verified.lock().unwrap() = Some(VerifiedState {
                state: lease.state.clone(),
                blob: record.blob,
                keys: self.keys.clone(),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "guard_write_tests.rs"]
mod tests;
