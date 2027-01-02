//! Guard the numbered image update and its retained rollback leg.

use super::{read_sandbox, sandbox_replacement_fields, signed, ApplyError, MongoSandboxStore};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use cma_am_mongo_primitives::guarded::GuardedWriteError;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{RuntimeBinding, Sandbox};
use layer3_adapter::RuntimeTransitionPermit;
use mongodb::bson;
use serde::{Deserialize, Serialize};

mod admission;
pub(in crate::store) use cma_core_store::sandbox_transactions::image_update_admission::receiver_epoch;
mod dispatch;
pub(crate) use dispatch::ImageUpdateBatchDispatch;
mod followup;
pub(in crate::store) use followup::ImageUpdateFollowup;
#[cfg(test)]
mod late_target_tests;
#[cfg(test)]
mod manual_ingress;
#[cfg(test)]
mod mongo_fixture;
pub(in crate::store) mod pause_handoff;
mod permits;
#[cfg(test)]
mod worker_fixture;
pub(crate) use permits::{ImageUpdateEffect, ImageUpdatePermit};
mod publication;
pub(crate) use publication::{ImageUpdatePublication, ImageUpdateReopenChanges};
mod recovery;
pub(in crate::store) use recovery::recovery_quiescence_filter;
#[cfg(test)]
mod settled;
mod terminal;
pub(super) use terminal::prepare_rollback_marker;

pub(in crate::store) struct PausedImageUpdate<'a> {
    pub(in crate::store) request_id: &'a str,
    pub(in crate::store) first_leg_id: &'a str,
    pub(in crate::store) target_image: &'a str,
    pub(in crate::store) owner_member: &'a str,
    pub(in crate::store) owner_epoch: u64,
    pub(in crate::store) admitted_at_ms: i64,
    pub(in crate::store) at: &'a str,
    pub(in crate::store) evidence: Option<&'a Sandbox>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::store) struct ImageUpdateIntent {
    pub(in crate::store) request_id: String,
    pub(in crate::store) target_image: String,
    pub(in crate::store) original_image: String,
    pub(in crate::store) first_leg_id: String,
    pub(in crate::store) first_leg_fence: i64,
}

pub(in crate::store) struct ActiveImageUpdate<'a> {
    pub(in crate::store) request_id: &'a str,
    pub(in crate::store) operation_id: &'a str,
    pub(in crate::store) target_image: &'a str,
    pub(in crate::store) owner_member: &'a str,
    pub(in crate::store) owner_epoch: u64,
    pub(in crate::store) admitted_at_ms: i64,
    pub(in crate::store) at: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImageUpdateTarget {
    pub(crate) request_id: String,
    pub(crate) operation_id: String,
    pub(crate) origin_fence: u64,
    pub(crate) target_image: String,
    pub(crate) original: RuntimeBinding,
    pub(crate) generation: u64,
}

impl ImageUpdateTarget {
    // formal: blocked — Read the original provider generation from the current Sandbox and admitted target. | Sandbox aggregate and cross-crate projection | Pass the retained binding, validated recovery operation, suspended binding and physical source generation to cma_operation_runner::fenced_timeout::image_update_rules::original_provider_generation. | store::sandbox_transactions::atomic_update::late_target_tests::receiver_dispatch::image_update_requires_the_admitted_home_and_generation_even_on_empty_reads
    fn original_provider_generation(&self, sandbox: &Sandbox) -> Result<u64, ApplyError> {
        use cma_operation_runner::fenced_timeout::image_update_rules::{
            original_provider_generation, OriginalProvider,
        };
        let recovery = sandbox
            .lifecycle
            .unpublished_recovery
            .as_ref()
            .map(|state| OriginalProvider {
                operation: &state.operation_id,
                validated: state.validate_for(sandbox).is_ok(),
                suspended: sandbox
                    .lifecycle
                    .suspended_runtime
                    .as_deref()
                    .map(image_binding),
                provider_generation: state.provider_source_generation(),
            });
        original_provider_generation(&self.operation_id, image_binding(&self.original), recovery)
            .ok_or_else(conflict)
    }
}

// formal: no decision — Borrow the five coordinates of the persisted binding.
fn image_binding(
    binding: &RuntimeBinding,
) -> cma_operation_runner::fenced_timeout::image_update_rules::PublishedBinding<'_> {
    cma_operation_runner::fenced_timeout::image_update_rules::PublishedBinding {
        runtime: &binding.runtime_id,
        generation: binding.provision_generation,
        boot: binding.boot_id.as_deref(),
        image: &binding.runtime_version,
        bound_at: &binding.bound_at,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImageUpdateRollback {
    pub(crate) target_finality: ImageUpdateTargetFinality,
    pub(crate) generation: u64,
    pub(crate) deadline_at_ms: i64,
}

impl ImageUpdateRollback {
    // formal: no decision — Borrow each field of the retained reservation.
    fn observation(
        &self,
    ) -> cma_operation_runner::fenced_timeout::image_update_rules::AnchorReservation<'_> {
        use cma_operation_runner::fenced_timeout::image_update_rules::{
            AnchorReservation, ImageIdentity,
        };
        let finality = &self.target_finality;
        AnchorReservation {
            target: ImageIdentity {
                operation: &finality.operation_id,
                origin: finality.origin_fence,
                runtime: &finality.runtime_id,
                target_generation: finality.target_generation,
            },
            suspended_generation: finality.suspended_generation,
            closed_launch: finality.closed_launch.as_ref().map(permits::transition_pin),
            generation: self.generation,
            deadline: self.deadline_at_ms,
        }
    }

    // formal: blocked — Compare the held reservation with the majority read before parking. | Cross-crate projection | Project both stored legs including the closed transition, generations and deadline into cma_operation_runner::fenced_timeout::image_update_rules::anchor_reservation. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::image_update_refuses_park_after_the_held_reservation_changes
    pub(crate) fn matches_reservation(&self, current: Option<&Self>) -> bool {
        cma_operation_runner::fenced_timeout::image_update_rules::anchor_reservation(
            self.observation(),
            current.map(Self::observation),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImageUpdateTargetFinality {
    pub(crate) operation_id: String,
    pub(crate) origin_fence: u64,
    pub(crate) runtime_id: String,
    pub(crate) target_generation: u64,
    pub(crate) suspended_generation: u64,
    pub(crate) closed_launch: Option<RuntimeTransitionPermit>,
}

impl ImageUpdateTargetFinality {
    fn matches(&self, target: &ImageUpdateTarget, original_provider_generation: u64) -> bool {
        use cma_operation_runner::fenced_timeout::image_update_rules::{
            image_finality, ImageIdentity,
        };
        image_finality(
            ImageIdentity {
                operation: &target.operation_id,
                origin: target.origin_fence,
                runtime: &target.original.runtime_id,
                target_generation: target.generation,
            },
            ImageIdentity {
                operation: &self.operation_id,
                origin: self.origin_fence,
                runtime: &self.runtime_id,
                target_generation: self.target_generation,
            },
            original_provider_generation,
            self.suspended_generation,
            self.closed_launch.as_ref(),
        )
    }
}

// formal: no decision — Project the rightmost separator and exact digest into cma_operation_runner::fenced_timeout::image_update_rules::image_immutable_target.
fn immutable_target(image: &str) -> bool {
    let parts = image.rsplit_once("@sha256:").map(|(name, digest)| {
        (name.as_bytes(), cma_core_store::rules::lower_hex_64(digest.as_bytes()))
    });
    cma_operation_runner::fenced_timeout::image_update_rules::image_immutable_target(parts)
}

#[cfg(test)]
#[test]
fn retained_target_matches_the_original_immutable_image_grammar() {
    let digest = "e".repeat(64);
    for name in ["", "a", "a//b", "a://b", "a@b", "a/b", ".a", "a-", "_a", "x:1", "x/y/z", "ü"] {
        for suffix in [digest.as_str(), "", "A", "not-a-digest"] {
            let image = format!("{name}@sha256:{suffix}");
            assert_eq!(immutable_target(&image), crate::agent_lifecycle::valid_immutable_image(&image));
        }
    }
    for name in ["a".repeat(2_048), "a".repeat(2_049)] {
        let image = format!("{name}@sha256:{digest}");
        assert_eq!(immutable_target(&image), crate::agent_lifecycle::valid_immutable_image(&image));
    }
    assert!(!immutable_target("unversioned"));
    assert!(!immutable_target(&format!("repo@sha256:{digest}@sha256:{digest}")));
    assert!(!immutable_target(&format!("repo@sha256:{}", "A".repeat(64))));
    assert!(immutable_target(&format!("repo@sha256:{digest}")));
}

// formal: blocked — Decode the admitted target and require the exact original operation. | BSON decoding and cross-crate projection | Borrow the actual origin, target generation and rollback image for cma_operation_runner::fenced_timeout::image_update_rules::image_target_read after checking the immutable image reference. | store::sandbox_transactions::atomic_update::late_target_tests::receiver_dispatch::image_update_takeover_replays_the_anchor_without_replacing_the_original_pin
fn read_target(
    row: &bson::Document,
    ctx: &OperationContext,
) -> Result<ImageUpdateTarget, SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt("invalid admitted image update target".into());
    let target: ImageUpdateTarget = bson::deserialize_from_document(
        row.get_document("op_image_update_target")
            .map_err(|_| invalid())?
            .clone(),
    )
    .map_err(|_| invalid())?;
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_recorded_rollback, image_target_read, ImageTargetRead,
    };
    if !image_target_read(
        &ctx.lease.op_id,
        ctx.lease.originating_fence(),
        ctx.runtime_generation,
        ImageTargetRead {
            operation: &target.operation_id,
            origin: target.origin_fence,
            generation: target.generation,
            original_image: &target.original.runtime_version,
            rollback_image: image_recorded_rollback(row.get_str("rollback_image")),
            immutable_target: immutable_target(&target.target_image),
        },
    ) {
        return Err(invalid());
    }
    Ok(target)
}

fn rfc3339_from_millis(now_ms: i64) -> Result<String, ApplyError> {
    let duration = u64::try_from(now_ms)
        .ok()
        .map(std::time::Duration::from_millis)
        .ok_or_else(conflict)?;
    std::time::SystemTime::UNIX_EPOCH
        .checked_add(duration)
        .map(layer2_core::rfc3339_at)
        .ok_or_else(conflict)
}

fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

fn corrupt(message: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(message))
}

fn guarded(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(message) => corrupt(message),
    }
}

impl MongoSandboxStore {
    pub(in crate::store) async fn matches_open_image_update(
        &self,
        sandbox: &Sandbox,
        target: &str,
    ) -> Result<bool, SandboxStoreError> {
        self.core().matches_open_image_update(sandbox, target).await
    }
}
