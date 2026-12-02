use super::*;
use crate::sandbox::worker::WORK_BATCH_SIZE;

pub(in crate::sandbox::worker) struct RegisteredCredentialReceiver {
    store: Arc<MongoSandboxStore>,
    custody: Arc<dyn SandboxReceiverCustody>,
    cursor: AsyncMutex<Option<ScopedCursor<SandboxId>>>,
}

impl RegisteredCredentialReceiver {
    pub(super) fn new(
        store: Arc<MongoSandboxStore>,
        custody: Arc<dyn SandboxReceiverCustody>,
    ) -> Self {
        Self {
            store,
            custody,
            cursor: AsyncMutex::default(),
        }
    }

    pub(super) async fn run_credential_deliveries(
        &self,
        worker: &SandboxWorker,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
    ) -> Result<usize, SandboxStoreError> {
        let rows = {
            let mut cursor = self.cursor.lock().await;
            let after = cursor
                .as_ref()
                .filter(|cursor| scope.accepts_cursor(cursor));
            let rows = self
                .store
                .due_credential_deliveries(
                    scope,
                    after.map(|cursor| &cursor.after),
                    WORK_BATCH_SIZE,
                )
                .await?;
            *cursor = rows
                .last()
                .filter(|_| rows.len() == usize::from(WORK_BATCH_SIZE))
                .map(|(sandbox, _)| ScopedCursor {
                    placement_revision: scope.placement_revision,
                    after: sandbox.id.clone(),
                });
            rows
        };
        let mut completed = 0;
        let mut first_error = None;
        for (sandbox, epoch) in rows {
            let candidate = ScopedCandidate {
                id: sandbox.id.clone(),
                sandbox_id: sandbox.id.clone(),
                shard_id: layer2_core::sandbox_shard_id(sandbox.id.as_str()),
                placement_revision: scope.placement_revision,
            };
            if !placement_accepts(routing, &candidate) {
                break;
            }
            let Some(_slot) = worker.scoped_inflight.reserve(&candidate.id) else {
                continue;
            };
            let result = async {
                let Some(proof) = self
                    .custody
                    .confirm_active_credential_receiver(scope, &sandbox, epoch)
                    .await?
                else {
                    return Ok(false);
                };
                if !placement_accepts(routing, &candidate) {
                    return Ok(false);
                }
                worker
                    .maintain_active_credential(
                        &self.store,
                        &sandbox,
                        proof,
                        scope.member_instance_id,
                        &|| placement_accepts(routing, &candidate),
                    )
                    .await
            }
            .await;
            match result {
                Ok(true) => completed += 1,
                Ok(false) | Err(SandboxStoreError::Conflict) => {}
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(completed), Err)
    }
}

#[cfg(test)]
impl SandboxWorker {
    pub(crate) fn install_credential_receiver(
        &self,
        store: Arc<MongoSandboxStore>,
        custody: Arc<dyn SandboxReceiverCustody>,
    ) -> Result<(), SandboxStoreError> {
        self.credential_receiver
            .set(RegisteredCredentialReceiver::new(store, custody))
            .map_err(|_| {
                SandboxStoreError::InvalidTransaction(
                    "Sandbox credential receiver is already registered",
                )
            })
    }
}
