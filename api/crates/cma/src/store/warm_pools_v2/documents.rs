//! CMA provider types and refusal mapping for the Pools BSON codecs.

use layer2_core::{
    sandbox::lifecycle::OpExecPhase,
    warm_pool::{LaneCandidateRelease, PoolClaimLease, PoolOpKind, PoolOpLease},
};
use layer3_adapter::agent_sandbox::{NativePoolBinding, NativePoolConfiguration};
use mongodb::bson::Document;
#[cfg(test)]
use mongodb::bson::{doc, Bson};
use serde::Serialize;

use super::WarmPoolV2StoreError;

pub(crate) use cma_pools::{AdminSettledOutcome, LaneReleaseDoc, PendingAdminSettlement};

pub(crate) type WarmPoolTargetDoc =
    cma_pools::WarmPoolTargetDoc<NativePoolConfiguration, NativePoolBinding>;

// formal: blocked — Preserve the exact signed BSON field at the CMA store boundary. | cma_pools::PoolTargetCodecError and WarmPoolV2StoreError | pool_signed_bson_field checks the value, and the refusal becomes Invalid with the original field. | store::warm_pools_v2::documents::target_codec_tests::signed_write_conversions_keep_their_exact_store_errors
pub(super) fn signed_u64(value: u64, field: &'static str) -> Result<i64, WarmPoolV2StoreError> {
    cma_pools::pool_signed_bson_field(value, field)
        .map_err(|error| WarmPoolV2StoreError::Invalid(error.0))
}

// formal: no decision — Forward the lease and preserve the refusal field from Pools.
pub(super) fn encode_op_lease(lease: &PoolOpLease) -> Result<Document, WarmPoolV2StoreError> {
    cma_pools::encode_pool_op_lease(lease).map_err(|error| WarmPoolV2StoreError::Invalid(error.0))
}

/// Build an `op_lease` payload for `guarded::preempt_with_fence` (which fills `op_fence`).
// formal: no decision — Forward all template fields in order and preserve the refusal field.
pub(super) fn encode_preempt_lease_template(
    op_id: &str,
    op_kind: PoolOpKind,
    owner_member: &str,
    admitted_fence: Option<u64>,
    lease_until_ms: i64,
    deadline_at_ms: i64,
    phase: OpExecPhase,
) -> Result<Document, WarmPoolV2StoreError> {
    cma_pools::encode_pool_preempt_lease_template(
        op_id,
        op_kind,
        owner_member,
        admitted_fence,
        lease_until_ms,
        deadline_at_ms,
        phase,
    )
    .map_err(|error| WarmPoolV2StoreError::Invalid(error.0))
}

#[cfg(test)]
fn decode_op_lease(raw: &Document) -> Result<Option<PoolOpLease>, WarmPoolV2StoreError> {
    cma_pools::decode_pool_op_lease(raw).map_err(|error| WarmPoolV2StoreError::Invalid(error.0))
}

// formal: no decision — Preserve the original candidate and error field.
pub(super) fn encode_candidate(
    candidate: &LaneCandidateRelease,
    target_replicas: Option<u32>,
) -> Result<Document, WarmPoolV2StoreError> {
    cma_pools::encode_pool_lane_candidate(candidate, target_replicas)
        .map_err(|error| WarmPoolV2StoreError::Invalid(error.0))
}

// formal: no decision — Forward the lane row and original refusal field.
#[cfg(test)]
pub(super) fn encode_lane_release(row: &LaneReleaseDoc) -> Result<Document, WarmPoolV2StoreError> {
    cma_pools::encode_pool_lane_release(row).map_err(|error| WarmPoolV2StoreError::Invalid(error.0))
}

// formal: no decision — Forward the lane row and original refusal field.
pub(super) fn decode_lane_release(raw: &Document) -> Result<LaneReleaseDoc, WarmPoolV2StoreError> {
    cma_pools::decode_pool_lane_release(raw).map_err(|error| WarmPoolV2StoreError::Invalid(error.0))
}

// formal: blocked — Carry the verified signed successor or the original revision error into CMA. | cma_pools::warm_pool and WarmPoolV2StoreError | next_signed_u64 supplies the in-range successor and overflow maps to Invalid with the revision field. | store::warm_pools_v2::documents::target_codec_tests::signed_write_conversions_keep_their_exact_store_errors
pub(super) fn next_revision(revision: u64) -> Result<i64, WarmPoolV2StoreError> {
    cma_pools::warm_pool::next_signed_u64(revision)
        .map(|next| next as i64)
        .ok_or(WarmPoolV2StoreError::Invalid("revision"))
}

// formal: no decision — Forward the typed target row and preserve the original invalid field.
pub(crate) fn encode_target(row: &WarmPoolTargetDoc) -> Result<Document, WarmPoolV2StoreError> {
    cma_pools::encode_pool_target(row).map_err(|error| WarmPoolV2StoreError::Invalid(error.0))
}

// formal: no decision — Read the target with its concrete provider types.
pub(crate) fn decode_target(raw: &Document) -> Result<WarmPoolTargetDoc, WarmPoolV2StoreError> {
    cma_pools::decode_pool_target(raw).map_err(|error| WarmPoolV2StoreError::Invalid(error.0))
}

// formal: no decision — Preserve the field on refusal from the shared BSON encoder.
pub(super) fn encode_serde<T: Serialize>(
    value: &T,
    field: &'static str,
) -> Result<Document, WarmPoolV2StoreError> {
    cma_pools::encode_pool_bson_document(value, field)
        .map_err(|error| WarmPoolV2StoreError::Invalid(error.0))
}

// formal: no decision — Preserve the field on refusal from the shared BSON decoder.
pub(super) fn decode_opt_serde<T: serde::de::DeserializeOwned>(
    raw: &Document,
    field: &'static str,
) -> Result<Option<T>, WarmPoolV2StoreError> {
    cma_pools::decode_optional_pool_bson_document(raw, field)
        .map_err(|error| WarmPoolV2StoreError::Invalid(error.0))
}

// formal: no decision — Keep the legacy error type while calling the Pools claim lease codec.
pub(super) fn encode_claim_lease(lease: &PoolClaimLease) -> Result<Document, WarmPoolV2StoreError> {
    cma_pools::encode_pool_claim_lease(lease)
        .map_err(|error| WarmPoolV2StoreError::Invalid(error.0))
}

// formal: no decision — Keep the original refusal field from the Pools claim lease codec.
pub(super) fn decode_claim_lease(raw: &Document) -> Result<PoolClaimLease, WarmPoolV2StoreError> {
    cma_pools::decode_pool_claim_lease(raw)
        .map_err(|error| WarmPoolV2StoreError::Invalid(error.0))
}

#[cfg(test)]
mod operation_lease_tests {
    use super::*;

    #[test]
    fn operation_lease_bson_keeps_its_original_and_write_fences() {
        let first = PoolOpLease::successor(
            None,
            "admin-resize".into(),
            PoolOpKind::ResizePool,
            "member-a".into(),
            40,
        )
        .unwrap();
        let first_bson = doc! {
            "op_id": "admin-resize",
            "op_kind": "resize_pool",
            "op_fence": 1_i64,
            "owner_member": "member-a",
            "lease_until_ms": 5_040_i64,
            "deadline_at_ms": 60_040_i64,
            "phase": "executing",
        };
        assert_eq!(encode_op_lease(&first).unwrap(), first_bson);

        let mut next = first.take_over("member-b".into(), 60).unwrap();
        next.phase = OpExecPhase::FencingRollback;
        let next_bson = doc! {
            "op_id": "admin-resize",
            "op_kind": "resize_pool",
            "op_fence": 2_i64,
            "owner_member": "member-b",
            "lease_until_ms": 5_060_i64,
            "deadline_at_ms": 60_040_i64,
            "phase": "fencing_rollback",
            "admitted_fence": 1_i64,
        };
        assert_eq!(encode_op_lease(&next).unwrap(), next_bson);
        assert_eq!(
            decode_op_lease(&doc! {"op_lease": next_bson}).unwrap(),
            Some(next),
        );
        for row in [doc! {}, doc! {"op_lease": Bson::Null}] {
            assert_eq!(decode_op_lease(&row).unwrap(), None);
        }
        assert!(matches!(
            decode_op_lease(&doc! {"op_lease": true}),
            Err(WarmPoolV2StoreError::Invalid("op_lease")),
        ));
    }

    #[test]
    fn preempt_lease_template_leaves_the_write_fence_for_the_driver() {
        let template = |admitted| {
            encode_preempt_lease_template(
                "admin-resize",
                PoolOpKind::ResizePool,
                "member-b",
                admitted,
                5_060,
                60_040,
                OpExecPhase::FencingRollback,
            )
        };
        let expected = doc! {
            "op_id": "admin-resize",
            "op_kind": "resize_pool",
            "owner_member": "member-b",
            "lease_until_ms": 5_060_i64,
            "deadline_at_ms": 60_040_i64,
            "phase": "fencing_rollback",
        };
        assert_eq!(template(None).unwrap(), expected);
        let mut with_origin = expected;
        with_origin.insert("admitted_fence", 1_i64);
        assert_eq!(template(Some(1)).unwrap(), with_origin);
        assert!(matches!(
            template(Some(u64::MAX)),
            Err(WarmPoolV2StoreError::Invalid("admitted_fence")),
        ));
    }
}

#[cfg(test)]
mod lane_release_codec_tests {
    use super::*;
    use layer2_core::warm_pool::{LaneRelease, WarmPoolLane};

    #[test]
    fn lane_release_codec_keeps_candidate_order_and_legacy_defaults() {
        let (release, _) = LaneRelease::bootstrap(WarmPoolLane::Agent)
            .stage_candidate("pool-next".into(), "example.invalid/runtime:v2".into(), 100)
            .unwrap();
        let newer = LaneReleaseDoc {
            release,
            candidate_target_replicas: Some(2),
            updated_at_ms: 200,
        };
        let mut encoded = encode_lane_release(&newer).unwrap();
        let expected = doc! {
            "_id": "agent",
            "status": "active",
            "shard_id": 157_i64,
            "release_seq": 0_i64,
            "active_image": Bson::Null,
            "active_default_pool_id": Bson::Null,
            "active_operator_replicas": Bson::Null,
            "candidate": {
                "pool_id": "pool-next",
                "target_image": "example.invalid/runtime:v2",
                "release_seq": 1_i64,
                "registered_at_ms": 100_i64,
                "deadline_at_ms": 900_100_i64,
                "target_replicas": 2_i64,
            },
            "op_lease": Bson::Null,
            "updated_at_ms": 200_i64,
        };
        assert_eq!(encoded.to_vec().unwrap(), expected.to_vec().unwrap());
        assert_eq!(decode_lane_release(&encoded).unwrap(), newer);

        encoded.insert("shard_id", 157_i32);
        encoded.insert("release_seq", 0_i32);
        encoded.remove("op_lease");
        encoded.remove("updated_at_ms");
        assert_eq!(
            decode_lane_release(&encoded).unwrap(),
            LaneReleaseDoc {
                updated_at_ms: 0,
                ..newer
            },
        );
    }

    #[test]
    fn lane_release_codec_preserves_the_first_refused_field() {
        let mut row = doc! {
            "_id": "unknown",
            "status": "retired",
            "candidate": true,
        };
        assert!(matches!(
            decode_lane_release(&row),
            Err(WarmPoolV2StoreError::Invalid("lane"))
        ));
        row.insert("_id", "agent");
        assert!(matches!(
            decode_lane_release(&row),
            Err(WarmPoolV2StoreError::Invalid("lane_release.status")),
        ));
        row.insert("status", "active");
        assert!(matches!(
            decode_lane_release(&row),
            Err(WarmPoolV2StoreError::Invalid("candidate")),
        ));
    }
}

#[cfg(test)]
mod target_codec_tests {
    use super::*;
    use layer2_core::warm_pool::{WarmPoolLane, WarmPoolMode, WarmPoolStatus};

    #[test]
    fn signed_write_conversions_keep_their_exact_store_errors() {
        let maximum = i64::MAX as u64;
        assert_eq!(signed_u64(0, "last_op_fence").unwrap(), 0);
        assert_eq!(signed_u64(maximum, "last_op_fence").unwrap(), i64::MAX);
        assert!(matches!(
            signed_u64(maximum + 1, "last_op_fence"),
            Err(WarmPoolV2StoreError::Invalid("last_op_fence"))
        ));
        assert_eq!(next_revision(0).unwrap(), 1);
        assert_eq!(next_revision(maximum - 1).unwrap(), i64::MAX);
        for refused in [maximum, u64::MAX] {
            assert!(matches!(
                next_revision(refused),
                Err(WarmPoolV2StoreError::Invalid("revision"))
            ));
        }
    }

    #[test]
    fn target_codec_keeps_legacy_defaults_and_its_fence_watermark() {
        let mut target = super::super::tests::synthetic_pool_target(
            WarmPoolLane::Agent,
            "pool-target-fixture",
            "example.invalid/runtime:v1",
            WarmPoolMode::OnDemandCold,
            WarmPoolStatus::Active,
            120,
        );
        target.revision = 0;
        target.last_op_fence = 0;
        let mut raw = encode_target(&target).unwrap();
        assert_eq!(raw.get_i64("revision").unwrap(), 1);
        assert_eq!(raw.get_i64("last_op_fence").unwrap(), 1);
        assert_eq!(raw.get_i64("active_claims").unwrap(), 0);

        raw.remove("revision");
        raw.remove("last_op_fence");
        raw.remove("created_at_ms");
        raw.remove("observed_ready_replicas");
        raw.insert("reconcile_requested", "historical malformed flag");
        let stored = decode_target(&raw).unwrap();
        assert_eq!(stored.revision, 1);
        assert_eq!(stored.last_op_fence, 1);
        assert!(!stored.reconcile_requested);
        assert_eq!(stored.observed_ready_replicas, 0);
        assert_eq!(stored.created_at_ms, 0);
        assert_eq!(stored.target.op_lease, target.target.op_lease);
    }

    #[test]
    fn target_codec_keeps_lease_identity_and_provider_refusal_order() {
        let mut raw = doc! {"op_lease": true, "_id": 9_i32};
        assert!(matches!(
            decode_target(&raw),
            Err(WarmPoolV2StoreError::Invalid("op_lease")),
        ));
        raw.remove("op_lease");
        assert!(matches!(
            decode_target(&raw),
            Err(WarmPoolV2StoreError::Invalid("_id")),
        ));

        let target = super::super::tests::synthetic_pool_target(
            WarmPoolLane::Agent,
            "pool-target-fixture",
            "example.invalid/runtime:v1",
            WarmPoolMode::OnDemandCold,
            WarmPoolStatus::Active,
            120,
        );
        let mut raw = encode_target(&target).unwrap();
        raw.insert("configuration", true);
        raw.insert("observed_ready_replicas", -1_i64);
        assert!(matches!(
            decode_target(&raw),
            Err(WarmPoolV2StoreError::Invalid("configuration")),
        ));
        raw.remove("configuration");
        assert!(matches!(
            decode_target(&raw),
            Err(WarmPoolV2StoreError::Invalid("observed_ready_replicas")),
        ));
    }
}
