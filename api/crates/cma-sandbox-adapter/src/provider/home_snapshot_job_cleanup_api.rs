use cma_sandbox_adapter::{
    home_export_job_release_policy::ExportPodFields,
    home_snapshot_job_cleanup::{
        export_job_inventory, release_export_job, ExportInventoryError, ExportReleaseError,
    },
};

use crate::{
    AdapterError, HomeSnapshotExportJobInventoryEntry, HomeSnapshotExportJobReceipt,
    HomeSnapshotExportJobRequest, Result,
};

use super::{failure, identity, invalid, PersistentHomeVolumes};

// formal: core — Validate the original recorded request and exact receipt before accepting an inventory row. | cma_sandbox_adapter::home_inventory_policy::durable_home_cursor
pub(super) async fn inventory(
    store: &PersistentHomeVolumes,
) -> Result<Vec<HomeSnapshotExportJobInventoryEntry>> {
    export_job_inventory(store.provider.export_pods(), store.provider.controller(), |pod| {
        let request = identity::recorded_request(pod)?;
        let receipt = store.export_job_receipt(&request, pod)?;
        Ok((
            receipt.pod_reference.clone(),
            HomeSnapshotExportJobInventoryEntry { request, receipt },
        ))
    })
    .await
    .map_err(|error| match error {
        ExportInventoryError::List(error) => failure("list snapshot exporters", error),
        ExportInventoryError::Record(error) => error,
        ExportInventoryError::Conflict => invalid(),
    })
}

// formal: core — Validate the original request and observed receipt, then use the exact provider fence. | cma_sandbox_adapter::home_export_job_release_policy::export_release_action
pub(super) async fn remove(
    store: &PersistentHomeVolumes,
    request: &HomeSnapshotExportJobRequest,
    receipt: Option<&HomeSnapshotExportJobReceipt>,
) -> Result<()> {
    request.validate()?;
    if let Some(receipt) = receipt {
        receipt.validate_for(request)?;
    }
    let Some(pod) = store.read_export_job(request).await? else {
        return Ok(());
    };
    let found = store.export_job_receipt(request, &pod)?;
    release_export_job(
        store.provider.export_pods(),
        receipt.map(fields),
        fields(&found),
        &pod,
        store.read_export_job(request),
    )
    .await
    .map_err(|error| match error {
        ExportReleaseError::Conflict => invalid(),
        ExportReleaseError::Delete(error) => failure("release exact snapshot exporter", error),
        ExportReleaseError::Observe(error) => error,
        ExportReleaseError::Pending => {
            AdapterError::Unavailable("snapshot exporter release is still pending".into())
        }
    })
}

// formal: no decision — Borrow every exporter receipt identity field.
fn fields(receipt: &HomeSnapshotExportJobReceipt) -> ExportPodFields<'_> {
    ExportPodFields {
        digest: &receipt.request_sha256,
        name: &receipt.pod_reference,
        uid: &receipt.pod_generation,
    }
}
