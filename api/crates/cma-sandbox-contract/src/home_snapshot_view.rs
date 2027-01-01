//! A distinct disk restored from the exact snapshot admitted for offline export.

use cma_runtime_wire::{home_volume::identifier, runtime_failure::WireValueError};
use serde::{Deserialize, Serialize};

pub mod checks;

/// Access the exact export request and the disk from which it was taken.
pub trait HomeSnapshotViewSource {
    type Error: From<WireValueError>;

    fn export_digest(&self) -> Result<String, Self::Error>;
    fn source_storage_reference(&self) -> &str;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotViewReceipt {
    pub request_sha256: String,
    pub volume_reference: String,
    pub volume_generation: String,
}

impl HomeSnapshotViewReceipt {
    // formal: core — Validate the original export request before comparing its restored view. | Export digest and provider identity | Pass the real source storage reference and authoritative export digest to the checked predicate. | home_snapshot_view::checks::check_receipt
    pub fn validate_for<R: HomeSnapshotViewSource>(&self, request: &R) -> Result<(), R::Error> {
        let digest = request.export_digest()?;
        if !checks::check_receipt(
            &self.request_sha256,
            &digest,
            &self.volume_reference,
            request.source_storage_reference(),
            &self.volume_generation,
            identifier,
        ) {
            return Err(WireValueError::Rejected(
                "snapshot export view does not match its source authority".into(),
            )
            .into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotViewObservation {
    pub receipt: HomeSnapshotViewReceipt,
    /// None while waiting for a consumer or the storage controller. Once verified,
    /// this exact backing volume may be observed without retaining the snapshot.
    pub bound_volume: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeSnapshotViewInventoryEntry<R> {
    pub request: R,
    pub receipt: HomeSnapshotViewReceipt,
}

impl<Request> HomeSnapshotViewSource for cma_runtime_wire::home_snapshot_export::HomeSnapshotExportRequest<Request>
where
    Request: cma_runtime_wire::home_snapshot_export::HomeSnapshotExportPolicy,
    Request::Error: From<WireValueError>,
{
    type Error = Request::Error;

    // formal: no decision — Forward the original export digest computation and exact refusal.
    fn export_digest(&self) -> Result<String, Self::Error> {
        self.computed_sha256()
    }

    // formal: no decision — Borrow the original snapshot disk reference.
    fn source_storage_reference(&self) -> &str {
        &self.snapshot.home.receipt.storage_reference
    }
}
