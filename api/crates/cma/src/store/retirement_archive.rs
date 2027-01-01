//! Bind the archives of retiring Sandboxes in Core Store to the application.
//! No startup initialization, DDL, source deletion or clearing transition.
use super::{durability::majority_collection, sandboxes::read_sandbox};
use crate::retirement_archive::{ExclusionReceipt, Request, Result, REFUSED};
use cma_core_store::guarded::{check_fence, FenceCheck, TransitionOutcome};
use cma_core_store::guarded_update;
use cma_core_store::retirement_archive::{
    evidence::{MANIFEST, RESTORE},
    original::{self, OriginalReaders},
    release::{ArchiveRelease, ArchiveReleasePort},
};
use layer2_core::sandbox::{retirement_archive::RetirementArchiveReceipt, Sandbox};
use layer3_adapter::permanent_custody::ObjectReceipt;
use mongodb::{bson::Document, Client, ClientSession, Collection, Database};
#[cfg(test)]
use {
    cma_core_store::retirement_archive::{
        evidence::{ADMITTED, ORIGINAL, RESTORE_EVIDENCE},
        original::binary,
    },
    layer2_core::sandbox::SandboxStatus,
    layer3_adapter::permanent_custody::digest,
    mongodb::bson::{doc, Bson},
};

#[cfg(test)]
mod admission;
mod census;
mod census_catalog;
mod completion;
mod export;
mod schema;
pub(in crate::store) use completion::{archive_pending, retirement_allows_removal};
#[cfg(test)]
pub(crate) use export::capture;
pub(crate) use export::read_census;
#[cfg(test)]
pub(crate) use schema::manifest_collections;
pub(crate) use schema::{matches_current, schema_sha256, validate_manifest_census};
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::{prepare_source, verify_legal_consent_census};

pub(crate) struct ArchiveStore {
    pub client: Client,
    pub database: Database,
}

impl ArchiveStore {
    fn parents(&self) -> Collection<Document> {
        majority_collection(&self.database, "sandboxes")
    }

    fn release(&self) -> ArchiveRelease<'_, Self> {
        ArchiveRelease {
            client: &self.client,
            parents: self.parents(),
            port: self,
        }
    }

    pub(crate) async fn inspect(&self, id: &str) -> Result<Document> {
        self.release().inspect(id).await
    }

    pub(crate) async fn original(&self, request: &Request, bytes: &[u8]) -> Result<Vec<u8>> {
        self.release().original(request, bytes).await
    }

    pub(crate) async fn manifest(&self, request: &Request, bytes: &[u8]) -> Result<ObjectReceipt> {
        self.release().reference(request, bytes, MANIFEST).await
    }

    pub(crate) async fn restore(&self, request: &Request, bytes: &[u8]) -> Result<ObjectReceipt> {
        self.release().reference(request, bytes, RESTORE).await
    }

    pub(crate) async fn retain_verification_evidence(
        &self,
        request: &Request,
        bytes: &[u8],
        verification: &[u8],
    ) -> Result<()> {
        self.release()
            .retain_verification(request, bytes, verification)
            .await
    }

    pub(crate) async fn complete(
        &self,
        request: &Request,
        bytes: &[u8],
        receipt: RetirementArchiveReceipt,
    ) -> Result<()> {
        self.release().complete(request, bytes, &receipt).await
    }
}

impl ArchiveReleasePort for ArchiveStore {
    const READERS: OriginalReaders = READERS;

    fn authority(&self, request: &Request) -> Result<ExclusionReceipt> {
        let bytes = crate::retirement_archive::export::exclusion(request)?;
        serde_json::from_slice(&bytes).map_err(|_| REFUSED)
    }

    async fn fence_current(
        &self,
        sandbox_id: &str,
        fence: u64,
        session: &mut ClientSession,
    ) -> Result<bool> {
        check_fence(&self.parents(), session, sandbox_id, fence)
            .await
            .map(|check| check == FenceCheck::Current)
            .map_err(|_| REFUSED)
    }

    async fn update_retiring(
        &self,
        sandbox_id: &str,
        fence: u64,
        update: Document,
        session: &mut ClientSession,
    ) -> Result<bool> {
        guarded_update!(
            &self.parents(),
            session,
            sandbox_id,
            fence,
            "retiring",
            update,
        )
        .await
        .map(|changed| changed == TransitionOutcome::Applied)
        .map_err(|_| REFUSED)
    }

    async fn record_usage(
        &self,
        sandbox: &Sandbox,
        sequence: u64,
        revision: u64,
        session: &mut ClientSession,
    ) -> Result<()> {
        use super::sandbox_usage::{record_collections, UsageObservation, EVENTS, STATES};
        record_collections(
            (
                &majority_collection(&self.database, STATES),
                &majority_collection(&self.database, EVENTS),
            ),
            session,
            sandbox,
            sequence,
            &sandbox.updated_at,
            (sequence, revision),
            UsageObservation::Lifecycle,
        )
        .await
        .map(|_| ())
        .map_err(|_| REFUSED)
    }
}

const READERS: OriginalReaders = OriginalReaders {
    sandbox: read_sandbox,
    origin_fence: |row, lease| {
        super::native_retirement_action::retirement_origin_fence(row, lease).ok()
    },
};

pub(crate) fn accepted(document: &Document, request: &Request, bytes: &[u8]) -> Result<Sandbox> {
    original::accepted(document, request, bytes, READERS)
}
