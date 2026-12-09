use super::{ExecutionError, Journal, TargetState, VerifiedState};
use crate::records::RecordError;
use cmaeg_core::{ids::RecordId, seal::seal_interaction};

impl Journal {
    pub(super) async fn try_insert_state(
        &self,
        state: &mut TargetState,
    ) -> Result<Option<VerifiedState>, ExecutionError> {
        let plaintext = serde_json::to_vec(state).map_err(|_| ExecutionError::Invalid)?;
        let sealed = seal_interaction(&self.keys, &state.id, &plaintext)
            .map_err(|_| ExecutionError::Unavailable)?;
        let result = self
            .records
            .put_expiring(
                &RecordId::new(&state.id).map_err(|_| ExecutionError::Invalid)?,
                &state.owner,
                &sealed,
                None,
                Some(state.retained_until),
            )
            .await;
        let blob = match result {
            Ok(1) => sealed,
            Ok(_) => return Err(ExecutionError::Corrupt),
            Err(RecordError::Conflict { .. }) => return Ok(None),
            Err(RecordError::Unavailable(_) | RecordError::Malformed(_)) => {
                // An uncertain create is owned only after exact readback, just
                // like an uncertain update. A conflict never overwrites its winner.
                let record = self
                    .read_record(&state.id)
                    .await
                    .map_err(|_| ExecutionError::Uncertain)?
                    .ok_or(ExecutionError::Uncertain)?;
                let stored: TargetState = self
                    .decode_record(&state.id, &record)
                    .map_err(|_| ExecutionError::Uncertain)?;
                if record.version != 1 || stored != *state {
                    return Err(ExecutionError::LostLease);
                }
                record.blob
            }
            Err(_) => return Err(ExecutionError::Unavailable),
        };
        state.version = 1;
        Ok(Some(VerifiedState::new(state, blob, self.keys.clone())))
    }
}
