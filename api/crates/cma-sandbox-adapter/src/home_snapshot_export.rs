//! Export authority for one immutable provider Home snapshot.

use cma_runtime_wire::home_snapshot_export::{HomeSnapshotExportPolicy, HomeSnapshotExportRequest};
use cma_runtime_wire::runtime_failure::WireValueError;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::pool_model_records::NativePoolClaimRequest;
use cma_runtime_wire::home_snapshot::HomeSnapshotPolicy;

pub(crate) mod conversations;
pub(crate) mod order;
pub(crate) mod validation;

use conversations::snapshot_conversation_set_allowed;
use validation::{snapshot_export_capture, snapshot_export_clock};

use cma_runtime_wire::home_snapshot_export::HomeSnapshotConversationIdentity;

impl<Spec, Network> HomeSnapshotExportPolicy for NativePoolClaimRequest<Spec, Network>
where
    Self: HomeSnapshotPolicy + Serialize,
    <Self as cma_runtime_wire::home_volume::HomeVolumeAuthority>::Error: From<WireValueError>,
{
    // formal: blocked — Convert the original validated provider timestamp to service seconds. | Kubernetes Time parsing | Preserve the original validation before reading the same stamp and apply the exact nonnegative clock rule. | snapshot_export::snapshot_export_clock_preserves_timestamp_and_refusal_order
    fn capture_seconds(export: &HomeSnapshotExportRequest<Self>) -> Result<u64, Self::Error> {
        export.validate()?;
        let observed = export.observation.captured_at.as_deref().and_then(capture_seconds);
        snapshot_export_clock(observed.ok_or_else(invalid)?).ok_or_else(|| invalid().into())
    }

    // formal: blocked — Validate retained export authority in the original order. | Kubernetes Time parsing and typed Home snapshot receipt | Check the original receipt before requiring an observed capture from a ready snapshot and validating the complete conversation set. | snapshot_export::snapshot_export_clock_preserves_timestamp_and_refusal_order
    fn validate_export(export: &HomeSnapshotExportRequest<Self>) -> Result<(), Self::Error> {
        export.observation.receipt.validate_for(&export.snapshot)?;
        let observed = export.observation.captured_at.as_deref().and_then(capture_seconds);
        snapshot_export_capture(observed, export.observation.ready, export.runtime_generation)
            .ok_or_else(invalid)?;
        Self::validate_conversation_set(&export.conversations)
    }

    // formal: core — Validate all retained identities and their order. | home_snapshot_export::conversations::snapshot_conversation_set_allowed
    fn validate_conversation_set(identities: &[HomeSnapshotConversationIdentity]) -> Result<(), Self::Error> {
        if !snapshot_conversation_set_allowed(identities) {
            return Err(invalid().into());
        }
        Ok(())
    }

    // formal: blocked — Hash the same validated export bytes in the original domain. | Serde JSON and digest encoding | First preserve the original validation and then hash the exact serialized request including the unrounded timestamp. | snapshot_export::snapshot_export_clock_preserves_timestamp_and_refusal_order
    fn export_digest(export: &HomeSnapshotExportRequest<Self>) -> Result<String, Self::Error> {
        export.validate()?;
        let bytes = serde_json::to_vec(export).map_err(|_| invalid())?;
        let mut digest = Sha256::new();
        digest.update(b"cma-home-snapshot-export-v1\0");
        digest.update(bytes);
        Ok(format!("{:x}", digest.finalize()))
    }
}

// formal: blocked — Read the original signed provider seconds. | Kubernetes Time and Serde JSON | Parse the exact supplied timestamp then observe the provider's whole-second value. | snapshot_export::snapshot_export_clock_preserves_timestamp_and_refusal_order
fn capture_seconds(stamp: &str) -> Option<i64> {
    let time: Time = serde_json::from_value(serde_json::Value::String(stamp.to_owned())).ok()?;
    Some(time.0.as_second())
}

// formal: no decision — Construct the original exact typed export rejection.
fn invalid() -> WireValueError {
    WireValueError::Rejected("snapshot export authority or receipt is inconsistent".into())
}
