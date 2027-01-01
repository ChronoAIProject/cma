//! The production account erasure worker. Every replica composes it whenever
//! account deletion is enabled; the receipt lease admits one at a time.
use std::sync::Arc;
use std::time::Duration;

use tokio::{sync::watch, task::JoinHandle};

use super::credentials::ManagedCredentialAuthority;
use crate::{
    config::Config,
    document_storage::maintenance::StorageMaintenance,
    store::account_erasure::{
        executor::{ErasureExecutor, GatewayResidue, IssuerKeyAuthority, ManagedKeyAuthority},
        Options,
    },
    store::MongoStores,
};
use layer2_core::account_deletion::{AccountDeletionStore, AccountErasureWorker};
use layer2_core::document_artifacts::DocumentBlobMaintenance;

/// Claim polling while no receipt is due.
const POLL: Duration = Duration::from_secs(1);
/// Receipt lease; the worker renews it every third of this during a step.
const LEASE: Duration = Duration::from_secs(30);
/// Committed drain evidence left unpublished is retried at this cadence.
const PUBLISH_RETRY: Duration = Duration::from_secs(15);
/// How long a completed receipt keeps its aggregate counts.
const TOMBSTONE_RETENTION: Duration = Duration::from_secs(30 * 24 * 60 * 60);

pub(crate) struct AccountErasure {
    worker: AccountErasureWorker,
    db: mongodb::Database,
}

impl AccountErasure {
    pub(crate) fn spawn(self, shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        tokio::spawn(async move {
            use crate::store::account_erasure::executor::{publish_unpublished, publish_until};
            // Evidence a crash left committed but unpublished is published
            // first, then retried while the worker idles.
            publish_unpublished(&self.db).await;
            tokio::join!(
                self.worker
                    .run(POLL, crate::shutdown::signalled(shutdown.clone())),
                publish_until(
                    &self.db,
                    PUBLISH_RETRY,
                    crate::shutdown::signalled(shutdown)
                ),
            );
        })
    }
}

/// The worker when account deletion is enabled. Without a NyxID issuer no
/// managed key can be proved absent, so receipts wait visibly at that step.
pub(super) fn compose(
    config: &Config,
    stores: &MongoStores,
    adapter: Arc<dyn layer3_adapter::SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    credentials: Option<&ManagedCredentialAuthority>,
    gateway: Option<Arc<dyn GatewayResidue>>,
    holder: &str,
) -> Result<Option<AccountErasure>, String> {
    if !config.account_deletion_enabled {
        return Ok(None);
    }
    let keys: Arc<dyn ManagedKeyAuthority> = match credentials {
        Some(authority) => Arc::new(IssuerKeyAuthority {
            issuer: authority.issuer.clone(),
            grants: authority.tokens.clone(),
        }),
        None => Arc::new(NoIssuer),
    };
    let blobs = match &config.document_storage {
        Some(storage) => Some(StorageMaintenance::new(
            storage.clone(),
            config.features.document_object_deletion,
        )? as Arc<dyn DocumentBlobMaintenance>),
        None => None,
    };
    let db = stores.account_deletions.database().clone();
    let executor = ErasureExecutor::new(
        db.clone(),
        stores.sandbox_model.clone(),
        adapter,
        keys,
        Options::from_config(config),
        config.deployment_id.clone(),
    )
    .with_blobs(blobs)
    .with_gateway(gateway);
    let store: Arc<dyn AccountDeletionStore> = stores.account_deletions.clone();
    let worker = AccountErasureWorker::new(
        store,
        Arc::new(executor),
        holder,
        LEASE,
        TOMBSTONE_RETENTION,
    );
    Ok(Some(AccountErasure { worker, db }))
}

/// The normal composition without a NyxID issuer, for restart tests outside
/// the composition module.
#[cfg(test)]
pub(crate) fn compose_without_issuer(
    config: &Config,
    stores: &MongoStores,
    adapter: Arc<dyn layer3_adapter::SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    holder: &str,
) -> Result<Option<AccountErasure>, String> {
    compose(config, stores, adapter, None, None, holder)
}

/// No issuer is configured: every proof of key absence is unavailable.
struct NoIssuer;

#[async_trait::async_trait]
impl ManagedKeyAuthority for NoIssuer {
    async fn issued_keys(
        &self,
        _: &layer2_core::SubjectId,
        _: Option<&layer2_core::sandbox::Sandbox>,
    ) -> Result<Vec<crate::store::account_erasure::executor::IssuedKey>, String> {
        Err("no NyxID issuer is configured".into())
    }
    async fn key_active(
        &self,
        _: &layer2_core::SubjectId,
        _: Option<&layer2_core::sandbox::Sandbox>,
        _: &str,
    ) -> Result<bool, String> {
        Err("no NyxID issuer is configured".into())
    }
    async fn revoke(
        &self,
        _: &layer2_core::SubjectId,
        _: Option<&layer2_core::sandbox::Sandbox>,
        _: &str,
    ) -> Result<(), String> {
        Err("no NyxID issuer is configured".into())
    }
}

#[cfg(test)]
#[path = "account_erasure_tests.rs"]
mod tests;
