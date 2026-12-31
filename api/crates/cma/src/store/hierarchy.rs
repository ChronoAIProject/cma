//! Application trait for the owner-facing hierarchy reads.

use cma_core_store::owner_hierarchy::{
    self, owner_filter,
    rules::{archive_is_the_completed_snapshot, ArchiveIdentity},
    unavailable, OwnerRowReaders,
};
use layer2_core::ids::{SandboxId, SubjectId, WorkspaceId, WorktreeId};
use layer2_core::sandbox::store::{Page, PageRequest, SandboxStoreError};
use layer2_core::sandbox::{
    HierarchyReadStore, Sandbox, SandboxHierarchyRecord, SandboxInventoryRecord, SandboxStatus,
    WorkspaceHierarchyRecord, Worktree,
};
use mongodb::bson::Document;

use super::sandbox_mongo::{MongoSandboxStore, RESOURCE_POLICIES};
mod snapshot;
use super::sandboxes::read_sandbox;

fn validate_inventory_policy(
    document: &Document,
    sandbox: &Sandbox,
) -> Result<(), SandboxStoreError> {
    owner_hierarchy::validate_inventory_policy(document, sandbox, |policy, sandbox| {
        super::resource_access::read_inventory_policy(policy)?.personal_owner_of(sandbox)
    })
}

#[async_trait::async_trait]
impl HierarchyReadStore for MongoSandboxStore {
    async fn read_snapshot_archive(
        &self,
        sandbox_id: &SandboxId,
        checkpoint: &layer2_core::sandbox::SandboxCheckpointRef,
    ) -> Result<layer2_core::sandbox::SandboxSnapshotDownload, SandboxStoreError> {
        let objects = self
            .checkpoint_objects
            .for_sandbox(sandbox_id.as_str())
            .map_err(|_| {
                SandboxStoreError::Corrupt("snapshot storage identity is invalid".into())
            })?;
        let mut archive = objects
            .download(&checkpoint.object_reference)
            .await
            .map_err(|_| {
                SandboxStoreError::Unavailable("snapshot archive is unavailable".into())
            })?;
        let completed = ArchiveIdentity {
            object_reference: &checkpoint.object_reference,
            sha256: &checkpoint.sha256,
        };
        let downloaded = ArchiveIdentity {
            object_reference: &archive.object_reference,
            sha256: &archive.sha256,
        };
        if !archive_is_the_completed_snapshot(completed, downloaded) {
            return Err(SandboxStoreError::Corrupt(
                "snapshot archive identity does not match the completed snapshot".into(),
            ));
        }
        let (send, chunks) = tokio::sync::mpsc::channel(2);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = send.closed() => break,
                    chunk = archive.chunks.recv() => {
                        let Some(chunk) = chunk else { break; };
                        let failed = chunk.is_err();
                        let chunk = chunk.map_err(|_| SandboxStoreError::Unavailable("snapshot download failed integrity verification or transport".into()));
                        if send.send(chunk).await.is_err() || failed { break; }
                    }
                }
            }
        });
        Ok(layer2_core::sandbox::SandboxSnapshotDownload {
            size_bytes: archive.size_bytes,
            chunks,
        })
    }

    async fn list_owner_sandbox_inventory(
        &self,
        owner: &SubjectId,
        status: Option<SandboxStatus>,
        exclude_retired: bool,
        page: &PageRequest,
    ) -> Result<Page<SandboxInventoryRecord>, SandboxStoreError> {
        let selected = self
            .list_owner_sandbox_roots(owner, status, exclude_retired, page)
            .await?;
        let mut items = Vec::with_capacity(selected.items.len());
        for sandbox in selected.items {
            let counts = self.core().hierarchy_counts(&sandbox.id).await?;
            items.push(SandboxInventoryRecord { sandbox, counts });
        }
        Ok(Page {
            items,
            next: selected.next,
        })
    }

    async fn list_owner_sandbox_roots(
        &self,
        owner: &SubjectId,
        status: Option<SandboxStatus>,
        exclude_retired: bool,
        page: &PageRequest,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        let filter = super::sandbox_quarantine::exclude(owner_filter(
            owner,
            status,
            exclude_retired,
            page.cursor.as_deref(),
        ));
        self.core()
            .owner_sandbox_page(
                filter,
                page,
                RESOURCE_POLICIES,
                OwnerRowReaders {
                    read_sandbox,
                    validate_policy: validate_inventory_policy,
                },
            )
            .await
    }

    async fn list_owner_sandbox_details_page(
        &self,
        owner: &SubjectId,
        status: Option<SandboxStatus>,
        exclude_retired: bool,
        page: &PageRequest,
    ) -> Result<Option<Page<layer2_core::sandbox::SandboxSummaryLineageRecord>>, SandboxStoreError>
    {
        snapshot::list_owner_details_page(self, owner, status, exclude_retired, page).await
    }

    async fn read_sandbox_hierarchy(
        &self,
        id: &SandboxId,
    ) -> Result<Option<SandboxHierarchyRecord>, SandboxStoreError> {
        match snapshot::read(self, snapshot::Target::Sandbox(id)).await? {
            snapshot::Reading::Sandbox(value) => Ok(value.map(|value| *value)),
            _ => unreachable!("requested Sandbox hierarchy"),
        }
    }

    async fn read_sandbox_detail(
        &self,
        id: &SandboxId,
    ) -> Result<Option<layer2_core::sandbox::SandboxDetailRecord>, SandboxStoreError> {
        let projection =
            self.runtime_policy
                .as_deref()
                .map_or(self.sandbox_agent_projection, |policy| {
                    crate::runtime_policy::enabled(
                        policy,
                        cma_runtime_policy::RuntimeSwitchKey::SandboxAgentProjection,
                    )
                });
        self.read_sandbox_detail_with_projection(id, projection)
            .await
    }

    async fn read_sandbox_detail_with_projection(
        &self,
        id: &SandboxId,
        projection: bool,
    ) -> Result<Option<layer2_core::sandbox::SandboxDetailRecord>, SandboxStoreError> {
        if !projection {
            return self
                .read_sandbox_hierarchy(id)
                .await
                .map(|record| record.map(layer2_core::sandbox::SandboxDetailRecord::Complete));
        }
        tracing::debug!(parent: None, "reading projected Sandbox Agent lineage");
        match snapshot::read(self, snapshot::Target::Detail(id)).await? {
            snapshot::Reading::Detail(value) => Ok(value.map(|value| *value)),
            _ => unreachable!("requested Sandbox detail"),
        }
    }

    async fn read_sandbox_details_batch(
        &self,
        ids: &[SandboxId],
    ) -> Result<Option<Vec<Option<layer2_core::sandbox::SandboxDetailRecord>>>, SandboxStoreError>
    {
        snapshot::read_batch(self, ids).await.map(Some)
    }

    async fn read_workspace_hierarchy(
        &self,
        id: &WorkspaceId,
    ) -> Result<Option<WorkspaceHierarchyRecord>, SandboxStoreError> {
        match snapshot::read(self, snapshot::Target::Workspace(id)).await? {
            snapshot::Reading::Workspace(value) => Ok(value.map(|value| *value)),
            _ => unreachable!("requested Workspace hierarchy"),
        }
    }

    async fn read_hierarchy_worktree(
        &self,
        id: &WorktreeId,
    ) -> Result<Option<Worktree>, SandboxStoreError> {
        self.core().get_worktree(id).await
    }
}
