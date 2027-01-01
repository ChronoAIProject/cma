//! Typed Home authority for resumable native inventory.
use cma_sandbox_contract::error::AdapterError;
use super::{
    api_error, native_home_recovery::recovery_origin, NativeHomeVolumes, NativePoolClaim,
    NativePoolHomeOrigin, Result,
};
use cma_sandbox_contract::inventory_cursor::{request, Child, InventoryCursor};
use super::HomeVolumeAttachment;
use crate::home_volume::HomeVolumeStore;
use crate::{
    native_home_inventory::NativeHomeInventory,
    native_home_inventory_policy::{
        home_inventory_claim_request, home_inventory_prefix, AttachmentRefusal, HomeInventoryPrefix,
    },
};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::api::DynamicObject;

pub(super) struct Cursor {
    store: NativeHomeVolumes,
    legacy: Option<Box<dyn InventoryCursor<HomeVolumeAttachment>>>,
    claims: Option<Box<dyn InventoryCursor<NativePoolClaim>>>,
    native: NativeHomeInventory<NativePoolClaim, NativePoolHomeOrigin, HomeVolumeAttachment>,
}

impl Cursor {
    // formal: no decision — Preserve the existing legacy and Claim cursors and initialize native observation state.
    pub(super) fn new(store: NativeHomeVolumes) -> Self {
        Self {
            legacy: store.legacy.inventory_cursor(),
            claims: Some(store.pools.claim_inventory_cursor()),
            store,
            native: NativeHomeInventory::default(),
        }
    }
}

#[async_trait::async_trait]
impl InventoryCursor<HomeVolumeAttachment> for Cursor {
    // formal: blocked — Finish the original legacy and Claim inventory prefixes before observing the native attachments. | typed inventory cursors and zero-LIST configuration | Refuse zero-LIST mode before any child starts and retain only completed child sequences. | home_inventory_tests::inventory_retries_only_the_slow_attachment_and_preserves_complete_prefix
    async fn advance(&mut self) -> Result<Option<Vec<HomeVolumeAttachment>>> {
        match home_inventory_prefix(
            self.store.pools.zero_list_enabled(),
            self.legacy.is_some(),
            self.claims.is_some(),
        ) {
            HomeInventoryPrefix::Refuse => Err(super::unavailable(
                "native Home inventory LIST is disabled under Warm Pool v2 zero-LIST mode",
            )),
            HomeInventoryPrefix::Legacy => {
                let legacy = self
                    .legacy
                    .as_mut()
                    .expect("inventory retained its legacy cursor");
                if let Some(items) = legacy.advance().await? {
                    self.native.accept_legacy(items);
                    self.legacy = None;
                }
                Ok(None)
            }
            HomeInventoryPrefix::Claims => {
                let claims = self
                    .claims
                    .as_mut()
                    .expect("inventory retained its Claim cursor");
                if let Some(items) = claims.advance().await? {
                    self.native.accept_claims(items);
                    self.claims = None;
                }
                Ok(None)
            }
            HomeInventoryPrefix::Native => {
                let store = &self.store;
                self.native
                    .advance(
                        |claim| qualifies_claim(store, claim),
                        async |claim| read_origin(store, claim).await,
                        attachment_names,
                        async |name| read_member(store, name).await,
                        async |name| read_volume(store, name).await,
                        |origin, member, volume| qualify_attachment(store, origin, member, volume),
                    )
                    .await
            }
        }
    }
}

// formal: blocked — Pass the actual native Home claim to the existing scope validation. | Layer 3 typed Home policy and provider scope | Skip legacy claims before looking up the native origin. | home_inventory_tests::inventory_retries_only_the_slow_attachment_and_preserves_complete_prefix
pub(super) fn qualifies_claim(store: &NativeHomeVolumes, claim: &NativePoolClaim) -> Result<bool> {
    let request = &claim.request.home;
    let Some(request) = home_inventory_claim_request(request.policy.is_native_vct(), request)
    else {
        return Ok(false);
    };
    store.native(request)?;
    Ok(true)
}

// formal: blocked — Reconstruct the expected Claim, reread it with the original budget, and verify the actual origin. | kube Api and Layer 3 typed recovery | Retain the exact error and lookup order. | home_inventory_tests::rejected_attachment_requires_fresh_item_validation_before_completion
async fn read_origin(
    store: &NativeHomeVolumes,
    original: &NativePoolClaim,
) -> Result<Option<NativePoolHomeOrigin>> {
    let desired = store.pools.native_recovery_claim(original)?;
    let claim = request(Child::ClaimRead, async {
        store
            .pools
            .claims
            .get_opt(&original.name)
            .await
            .map_err(api_error)
    })
    .await?;
    recovery_origin(original, &desired, claim)
}

// formal: blocked — Resolve the exact retained member and storage references. | Layer 3 typed Home | Refuse a missing Sandbox name before resolving the PVC name. | home_inventory_tests::inventory_retries_only_the_slow_attachment_and_preserves_complete_prefix
fn attachment_names(origin: &NativePoolHomeOrigin) -> Result<(&str, String)> {
    let name = origin
        .claim
        .sandbox_name
        .as_deref()
        .ok_or_else(|| super::rejected("native Sandbox missing"))?;
    Ok((name, origin.storage_reference()?))
}

// formal: blocked — Read the exact named Sandbox using the original bounded inventory request. | kube Api and inventory request timer | Preserve an absent member and the original provider error. | home_inventory_tests::outer_cancellation_retains_successful_parallel_child
async fn read_member(store: &NativeHomeVolumes, name: &str) -> Result<Option<DynamicObject>> {
    request(Child::AttachmentRead, async {
        store.pools.members.get_opt(name).await.map_err(api_error)
    })
    .await
}

// formal: blocked — Read the exact named PVC using the original bounded inventory request. | kube Api and inventory request timer | Preserve an absent volume and the original provider error. | home_inventory_tests::outer_cancellation_retains_successful_parallel_child
async fn read_volume(
    store: &NativeHomeVolumes,
    name: &str,
) -> Result<Option<PersistentVolumeClaim>> {
    request(Child::AttachmentRead, async {
        store.pools.volumes.get_opt(name).await.map_err(api_error)
    })
    .await
}

// formal: blocked — Forward original attachment read results and classify only the typed rejection as a reset. | Layer 3 AdapterError and existing recovered native attachment | Preserve the exact result before a publication or retry. | home_inventory_tests::rejected_attachment_requires_fresh_item_validation_before_completion
fn qualify_attachment(
    store: &NativeHomeVolumes,
    origin: &NativePoolHomeOrigin,
    member: Option<DynamicObject>,
    volume: Result<Option<PersistentVolumeClaim>>,
) -> std::result::Result<Option<HomeVolumeAttachment>, AttachmentRefusal<AdapterError>> {
    store
        .pools
        .recovered_native_attachment(origin, Ok(member), volume)
        .map_err(classify_attachment_refusal)
}

// formal: blocked — Preserve the entire original error and reset only for Rejected. | Layer 3 AdapterError | Exhaustively classify actual errors without converting their payloads. | home_inventory_tests::inventory_reset_preserves_all_raw_adapter_error_variants
pub(super) fn classify_attachment_refusal(error: AdapterError) -> AttachmentRefusal<AdapterError> {
    match error {
        error @ AdapterError::Rejected(_) => AttachmentRefusal::Rejected(error),
        error @ (AdapterError::PromptNotWritten(_)
        | AdapterError::InputAuthorityUnavailable(_)
        | AdapterError::Unavailable(_)
        | AdapterError::DesktopStarting
        | AdapterError::DesktopFailed
        | AdapterError::NativeClaimNotReady(_)
        | AdapterError::InitializeWorkspaceDiscarded(_)
        | AdapterError::AdmittedSandboxSpecDrift
        | AdapterError::NativePoolConfigurationDrift
        | AdapterError::NativePoolBindingUidMismatch
        | AdapterError::NativePoolTargetWatermarkDrift
        | AdapterError::NativePoolTargetSuperseded
        | AdapterError::NativePoolDrainUnrecordedClaim
        | AdapterError::NativePoolDrainAttachedMember
        | AdapterError::NativePoolDefinitionAbsent { .. }
        | AdapterError::AccessRevoked
        | AdapterError::StaleFence { .. }
        | AdapterError::SkillUpgradeRefused(_)
        | AdapterError::OperationIdentityConflict(_)
        | AdapterError::RuntimeLedgerHold(_)
        | AdapterError::RuntimeStartupHold(_)
        | AdapterError::AtCapacity(_)
        | AdapterError::TransactionCleanupCapacityExhausted
        | AdapterError::RuntimeCapacity(_)
        | AdapterError::Unsupported(_)
        | AdapterError::RuntimeContractMismatch(_)
        | AdapterError::RuntimeTargetStartupExited(_)) => AttachmentRefusal::Retry(error),
    }
}
