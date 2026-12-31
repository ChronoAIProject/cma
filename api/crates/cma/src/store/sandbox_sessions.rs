//! Short lived desktop session leases used by inactivity admission.

use cma_core_store::sandbox_storage::legacy_sessions::expiry_index;
pub(super) use cma_core_store::sandbox_storage::legacy_sessions::is_legacy_v1;
use layer2_core::sandbox::store::{SandboxSessionStore, SandboxStoreError};
use layer2_core::SandboxId;

use super::sandbox_mongo::MongoSandboxStore;

pub(super) use cma_core_store::sandbox_storage::desktop_lease_evidence::MAX_SESSION_ID_BYTES;

/// The original database and service tests of the moved claim. Their names are part of the MongoDB contract.
#[cfg(test)]
mod exclusive {
    use super::MongoSandboxStore;
    use cma_core_store::sandbox_storage::exclusive_sessions::{exact, stamp};
    use layer2_core::sandbox::store::{DesktopSessionRequest, SandboxStoreError};
    use layer3_adapter::DesktopOwnership;
    use mongodb::bson::Document;
    use std::time::Duration;

    mod mongo_tests;
    mod process_tests;
    mod service_tests;
}

#[async_trait::async_trait]
impl SandboxSessionStore for MongoSandboxStore {
    async fn acquire_exclusive_sandbox_session(
        &self,
        request: &layer2_core::sandbox::store::DesktopSessionRequest,
    ) -> Result<layer3_adapter::DesktopOwnership, SandboxStoreError> {
        self.core()
            .claim_exclusive_desktop(request, None, super::work_schema::query)
            .await
    }

    async fn renew_exclusive_sandbox_session(
        &self,
        request: &layer2_core::sandbox::store::DesktopSessionRequest,
        authority: &layer3_adapter::DesktopOwnership,
    ) -> Result<layer3_adapter::DesktopOwnership, SandboxStoreError> {
        self.core()
            .claim_exclusive_desktop(request, Some(authority), super::work_schema::query)
            .await
    }

    async fn release_exclusive_sandbox_session(
        &self,
        authority: &layer3_adapter::DesktopOwnership,
    ) -> Result<(), SandboxStoreError> {
        self.core().release_exclusive_desktop(authority).await
    }

    async fn open_sandbox_session(
        &self,
        sandbox_id: &SandboxId,
        session_id: &str,
        lease_expires_at: &str,
    ) -> Result<(), SandboxStoreError> {
        self.core()
            .open_sandbox_session(
                sandbox_id,
                session_id,
                lease_expires_at,
                super::work_schema::query,
            )
            .await
    }

    async fn renew_sandbox_session(
        &self,
        sandbox_id: &SandboxId,
        session_id: &str,
        lease_expires_at: &str,
    ) -> Result<(), SandboxStoreError> {
        self.core()
            .renew_sandbox_session(
                sandbox_id,
                session_id,
                lease_expires_at,
                super::work_schema::query,
            )
            .await
    }

    async fn close_sandbox_session(
        &self,
        sandbox_id: &SandboxId,
        session_id: &str,
    ) -> Result<(), SandboxStoreError> {
        self.core()
            .close_sandbox_session(sandbox_id, session_id, super::work_schema::query)
            .await
    }

    async fn has_open_sandbox_session(
        &self,
        sandbox_id: &SandboxId,
        observed_at: &str,
    ) -> Result<bool, SandboxStoreError> {
        self.core()
            .has_open_sandbox_session(sandbox_id, observed_at)
            .await
    }
}

pub(super) async fn ensure_indexes(
    collection: &mongodb::Collection<mongodb::bson::Document>,
) -> Result<(), layer2_core::StoreError> {
    crate::store::schema::startup_indexes(collection, [expiry_index()])
        .await
        .map(|_| ())
        .map_err(|error| layer2_core::StoreError::Unavailable(error.to_string()))
}
