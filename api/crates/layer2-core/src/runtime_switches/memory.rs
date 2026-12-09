use std::{collections::BTreeMap, sync::Mutex, time::Instant};

use cma_runtime_policy::Revision;
use uuid::Uuid;

use super::{
    AuthorizedChange, ChangeId, ChangeReceipt, ChangeResult, ConfirmedSwitches, RuntimeSwitchStore,
    StoredSwitches, SwitchFailure,
};

type Receipts = BTreeMap<(Uuid, Uuid), (String, ChangeReceipt)>;

#[derive(Default)]
pub struct MemorySwitchStore {
    state: Mutex<(Option<StoredSwitches>, Receipts)>,
}

impl MemorySwitchStore {
    pub fn seeded(stored: StoredSwitches) -> Self {
        Self {
            state: Mutex::new((Some(stored), BTreeMap::new())),
        }
    }
}

#[async_trait::async_trait]
impl RuntimeSwitchStore for MemorySwitchStore {
    async fn read(&self) -> Result<StoredSwitches, SwitchFailure> {
        self.state
            .lock()
            .unwrap()
            .0
            .clone()
            .ok_or(SwitchFailure::Uninitialized)
    }

    async fn change(&self, change: AuthorizedChange) -> Result<ChangeResult, SwitchFailure> {
        let started = Instant::now();
        let id = change.command().id();
        let digest = change.request_digest()?;
        let mut state = self.state.lock().unwrap();
        if let Some((original, receipt)) = state.1.get(&(id.epoch, id.operation_id)) {
            if &digest != original {
                return Err(SwitchFailure::OperationConflict);
            }
            return Ok(ChangeResult {
                receipt: receipt.clone(),
                installation: None,
            });
        }
        let current = state.0.clone().ok_or(SwitchFailure::Uninitialized)?;
        let (stored, receipt) = change.apply(current, 0)?;
        let snapshot = stored.snapshot().map_err(|_| SwitchFailure::Malformed)?;
        state.0 = Some(stored);
        state
            .1
            .insert((id.epoch, id.operation_id), (digest, receipt.clone()));
        Ok(ChangeResult {
            receipt,
            installation: Some(ConfirmedSwitches {
                snapshot,
                observed_since: started,
            }),
        })
    }

    async fn receipt(&self, id: ChangeId) -> Result<Option<ChangeReceipt>, SwitchFailure> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .1
            .get(&(id.epoch, id.operation_id))
            .map(|(_, receipt)| receipt.clone()))
    }

    async fn history(
        &self,
        epoch: Uuid,
        after: Revision,
        limit: u32,
    ) -> Result<Vec<ChangeReceipt>, SwitchFailure> {
        let mut receipts: Vec<_> = self
            .state
            .lock()
            .unwrap()
            .1
            .values()
            .map(|(_, receipt)| receipt)
            .filter(|receipt| receipt.id.epoch == epoch && receipt.version.revision > after)
            .cloned()
            .collect();
        receipts.sort_by_key(|receipt| receipt.version.revision);
        receipts.truncate(limit as usize);
        Ok(receipts)
    }
}
