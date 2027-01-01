//! Native homes are created/deleted by CRDs; legacy receipts retain their original store.
use cma_sandbox_contract::inventory_cursor::InventoryCursor;
use cma_runtime_wire::home_volume::{HomeVolumePolicy, HomeVolumeRequest, HomeVolumeScope};
use cma_sandbox_contract::error::AdapterError;
use super::{
    api_error, rejected, unavailable, AgentSandboxConfig, AgentSandboxPools, NativePoolCleanup,
    NativePoolHomeOrigin, PoolReflectorCache, Result,
};
use super::{HomeVolumeAttachment, HomeVolumeReceipt};
use crate::{provider::PersistentHomeVolumes, HomeVolumeStore};
use crate::{
    native_home_store::{
        confirm_home_descendants_absent, native_home_preflight, observe_named_home_absence,
        NativeHomeResources,
    },
    native_home_store_policy::{
        native_home_accepts_scope, native_home_inventory_state,
        native_home_no_receipt_needs_inventory, native_home_route, NativeHomeRoute,
        ReceiptlessHomeState,
    },
};
use kube::Client;

type HomeProvisionReceipt = cma_sandbox_contract::home_finality::HomeProvisionReceipt<super::NativePoolClaimRequest>;
type HomeDeleteReceipt = cma_sandbox_contract::home_finality::HomeDeleteReceipt<super::NativePoolClaimRequest>;
type HomeFinalityReceipt = cma_sandbox_contract::home_finality::HomeFinalityReceipt<super::NativePoolClaimRequest>;

#[derive(Clone)]
pub struct NativeHomeVolumes {
    pub(super) pools: AgentSandboxPools,
    pub(super) legacy: PersistentHomeVolumes,
    client: Client,
    scope: HomeVolumeScope,
}
impl NativeHomeVolumes {
    // formal: blocked — Construct the original native and legacy stores over the validated namespace and authority. | Layer 3 configuration and Home scope | Keep configuration validation and the exact authority inputs before constructing either client. | native_home_tests::native_migration_keeps_same_cluster_legacy_inventory_and_scope_once
    pub fn new(client: Client, config: AgentSandboxConfig, api_authority: &str) -> Result<Self> {
        config.validate()?;
        let scope = HomeVolumeScope::from_authority(
            "native-vct-empty-v1",
            &[api_authority, &config.namespace, &config.deployment],
        )?;
        Ok(Self {
            legacy: PersistentHomeVolumes::namespaced(
                client.clone(),
                &config.namespace,
                &config.deployment,
                api_authority,
            )?,
            pools: AgentSandboxPools::new(client.clone(), config),
            client,
            scope,
        })
    }
    // formal: blocked — Forward the original zero-LIST mode to the same native pool client. | Layer 3 native pool setter | Preserve zero-LIST behavior at all existing Home callers. | native_home_tests::wpv2_zero_list_mode_fails_closed_without_issuing_forbidden_lists
    pub fn with_zero_list_mode(mut self, enabled: bool) -> Self {
        self.pools.set_zero_list_mode(enabled);
        self
    }
    // formal: blocked — Forward the shared reflector to the same native pool client. | Layer 3 native pool setter | Keep the same shared cache and provider path. | native_home_tests::wpv2_zero_list_mode_fails_closed_without_issuing_forbidden_lists
    pub fn with_reflector_cache(mut self, reflector: std::sync::Arc<PoolReflectorCache>) -> Self {
        self.pools.set_reflector_cache(reflector);
        self
    }
    // formal: blocked — Check the original Home policy before its existing legacy or native provider preflight. | Layer 3 policy and provider discovery | Retain validation and the exact typed route. | native_home_tests::native_migration_keeps_same_cluster_legacy_inventory_and_scope_once
    pub async fn preflight(&self, policy: &HomeVolumePolicy) -> Result<()> {
        policy.validate()?;
        if !policy.is_native_vct() {
            return self.legacy.preflight(policy).await;
        }
        native_home_preflight(&self.client, api_error, unavailable).await
    }
    // formal: blocked — Validate and admit the original typed Home request under the existing authority. | Layer 3 Home scope and policy | Forward the actual optional request scope and both provider scopes. | native_home_tests::native_migration_keeps_same_cluster_legacy_inventory_and_scope_once
    pub(super) fn native(&self, request: &HomeVolumeRequest) -> Result<bool> {
        request.validate()?;
        let legacy = self.legacy.allocation_scope();
        match native_home_route(
            request.policy.is_native_vct(),
            request.scope.as_ref().map(HomeVolumeScope::as_str),
            self.scope.as_str(),
            legacy.as_ref().map(HomeVolumeScope::as_str),
        ) {
            NativeHomeRoute::Native => Ok(true),
            NativeHomeRoute::Legacy => Ok(false),
            NativeHomeRoute::ForeignNative => {
                Err(rejected("native VCT belongs to another authority"))
            }
            NativeHomeRoute::ForeignLegacy => {
                Err(rejected("legacy native home belongs to another authority"))
            }
        }
    }
    // formal: blocked — Admit provider absence using the original typed Home origin and Pod ownership. | Layer 3 retained Home origin and Kubernetes reads | Validate authority before calculating the deferred PVC name and require all original named reads before Pod finality. | native_home_tests::native_cleanup_waits_for_controller_gc_and_rejects_same_name_replacement
    async fn absent(&self, origin: &NativePoolHomeOrigin) -> Result<()> {
        origin.validate_for(
            &self.pools.config.namespace,
            &self.pools.config.deployment,
            &origin.claim.request.home,
        )?;
        let member_name = origin
            .claim
            .sandbox_name
            .as_deref()
            .ok_or_else(|| rejected("native Sandbox identity missing"))?;
        observe_named_home_absence(
            NativeHomeResources {
                claims: &self.pools.claims,
                members: &self.pools.members,
                volumes: &self.pools.volumes,
            },
            &origin.claim.name,
            member_name,
            || origin.storage_reference(),
            api_error,
            unavailable,
        )
        .await?;
        self.pools
            .observe_cleanup_pods(&NativePoolCleanup {
                request: origin.claim.request.clone(),
                claim: Some(origin.claim.clone()),
                members: vec![super::NativePoolMember {
                    name: origin.claim.sandbox_name.clone().unwrap(),
                    uid: origin.sandbox_uid.clone(),
                    pvc_uid: Some(origin.pvc_uid.clone()),
                }],
            })
            .await?
            .require_absence()
    }
}
#[async_trait::async_trait]
impl HomeVolumeStore for NativeHomeVolumes {
    // formal: blocked — Require the original native Home receipt and all descendant absence observations. | Layer 3 typed receipt and provider reads | Preserve namespace, raw member and exact Home storage finality order. | native_home_tests::native_cleanup_waits_for_controller_gc_and_rejects_same_name_replacement
    async fn confirm_allocation_absent(&self, home: &HomeVolumeAttachment) -> Result<()> {
        home.validate_for(&home.request.sandbox_id)?;
        if !self.native(&home.request)? {
            return Err(rejected("allocation absence requires a native home"));
        }
        let origin = home
            .receipt
            .native_authority
            .as_deref()
            .ok_or_else(|| rejected("native home authority missing"))?;
        confirm_home_descendants_absent(
            self.absent(origin),
            || {
                origin
                    .claim
                    .sandbox_name
                    .as_deref()
                    .ok_or_else(|| rejected("native Sandbox identity missing"))
            },
            self.pools.cleanup_members(&origin.claim),
            |name| {
                self.pools
                    .prove_retirement_volumes_absent(name, &origin.sandbox_uid, home)
            },
            unavailable,
        )
        .await
    }

    // formal: no decision — Clone the original native Home allocation scope.
    fn allocation_scope(&self) -> Option<HomeVolumeScope> {
        Some(self.scope.clone())
    }
    // formal: blocked — Check native or legacy Home authority in the existing order. | Layer 3 Home scope | Use the exact native scope then the original fallback. | native_home_tests::native_migration_keeps_same_cluster_legacy_inventory_and_scope_once
    fn accepts_scope(&self, scope: &HomeVolumeScope) -> bool {
        let legacy = self.legacy.allocation_scope();
        native_home_accepts_scope(
            scope.as_str(),
            self.scope.as_str(),
            legacy.as_ref().map(HomeVolumeScope::as_str),
        )
    }
    // formal: blocked — Return only a complete original Home inventory. | Layer 3 cursor and zero-LIST mode | Preserve the disabled-mode refusal and complete cursor result. | native_home_tests::wpv2_zero_list_mode_fails_closed_without_issuing_forbidden_lists
    async fn inventory(&self) -> Result<Vec<HomeVolumeAttachment>> {
        if self.pools.zero_list_enabled() {
            return Err(unavailable(
                "native Home inventory LIST is disabled under Warm Pool v2 zero-LIST mode",
            ));
        }
        let mut cursor = super::home_inventory::Cursor::new(self.clone());
        loop {
            if let Some(items) = InventoryCursor::advance(&mut cursor).await? {
                return Ok(items);
            }
        }
    }
    // formal: no decision — Construct the existing cursor over the cloned Home store.
    fn inventory_cursor(&self) -> Option<Box<dyn InventoryCursor<HomeVolumeAttachment>>> {
        Some(Box::new(super::home_inventory::Cursor::new(self.clone())))
    }
    // formal: blocked — Use the original legacy direct preparation route after typed admission. | Layer 3 Home store and policy | Native VCT still needs its persisted Claim. | native_home_tests::empty_vct_initializes_root_once_and_adopts_without_seed_or_pvc_writes
    async fn prepare(&self, request: &HomeVolumeRequest) -> Result<HomeVolumeReceipt> {
        if !self.native(request)? {
            return self.legacy.prepare(request).await;
        }
        Err(rejected(
            "native VCT must be allocated through its persisted SandboxClaim",
        ))
    }
    // formal: blocked — Verify the original typed Home under its native or legacy authority. | Layer 3 Home receipt and provider observation | Require the identical retained native Home or use the original legacy check. | native_home_tests::native_home_refuses_replaced_uid_owner_storage_or_snapshot_after_adoption
    async fn verify(&self, home: &HomeVolumeAttachment) -> Result<()> {
        home.validate_for(&home.request.sandbox_id)?;
        if !self.native(&home.request)? {
            return self.legacy.verify(home).await;
        }
        let origin = home
            .receipt
            .native_authority
            .as_deref()
            .ok_or_else(|| rejected("native home authority missing"))?;
        if self.pools.recover_known_native_vct(origin).await?.as_ref() != Some(home) {
            return Err(rejected(AdapterError::NATIVE_HOME_IDENTITY_REFUSAL));
        }
        Ok(())
    }
    // formal: blocked — Remove captures only through the original legacy store. | Layer 3 Home receipt and store | Validate the typed receipt before routing and preserve the native settled result. | native_home_tests::empty_vct_initializes_root_once_and_adopts_without_seed_or_pvc_writes
    async fn remove_captures(&self, home: &HomeVolumeAttachment) -> Result<()> {
        home.validate_for(&home.request.sandbox_id)?;
        if self.native(&home.request)? {
            Ok(())
        } else {
            self.legacy.remove_captures(home).await
        }
    }
    // formal: blocked — Require original native Home finality or use the original legacy removal. | Layer 3 typed request, receipt and provider inventory | Preserve the missing-receipt zero-LIST refusal and exact known authority. | native_home_tests::native_cleanup_waits_for_controller_gc_and_rejects_same_name_replacement
    async fn remove(
        &self,
        request: &HomeVolumeRequest,
        receipt: Option<&HomeVolumeReceipt>,
    ) -> Result<()> {
        if !self.native(request)? {
            return self.legacy.remove(request, receipt).await;
        }
        if let Some(receipt) = receipt {
            receipt.validate_for(request)?;
            self.absent(
                receipt
                    .native_authority
                    .as_deref()
                    .ok_or_else(|| rejected("native home authority missing"))?,
            )
            .await
        } else {
            let found = if native_home_no_receipt_needs_inventory(self.pools.zero_list_enabled()) {
                Some(
                    self.pools
                        .inventory_claims()
                        .await?
                        .iter()
                        .any(|claim| claim.request.home == *request),
                )
            } else {
                None
            };
            match native_home_inventory_state(found) {
                ReceiptlessHomeState::Absent => Ok(()),
                ReceiptlessHomeState::NeedReceipt => Err(unavailable(
                    "native home removal without recorded authority remains pending",
                )),
                ReceiptlessHomeState::ClaimPending => {
                    Err(unavailable("native home claim cleanup remains pending"))
                }
            }
        }
    }
    // formal: blocked — Keep native Homes outside the direct legacy dispatch path. | Layer 3 typed Home request and legacy provider planning | Pass the original request and operation only after legacy admission. | native_home_tests::native_migration_keeps_same_cluster_legacy_inventory_and_scope_once
    async fn plan_dispatch<'a>(
        &'a self,
        request: &'a HomeVolumeRequest,
        operation: &'a str,
    ) -> Result<crate::HomePreparation<'a>> {
        if self.native(request)? {
            return Err(rejected(
                "native controller creation has no direct Home POST",
            ));
        }
        self.legacy.plan_dispatch(request, operation).await
    }

    // formal: blocked — Keep the original receipted legacy preparation path. | Layer 3 typed Home preparation | Forward exact request and operation after rejecting native admission. | native_home_tests::native_migration_keeps_same_cluster_legacy_inventory_and_scope_once
    async fn prepare_receipted(
        &self,
        request: &HomeVolumeRequest,
        operation: &str,
    ) -> Result<HomeProvisionReceipt> {
        if self.native(request)? {
            return Err(rejected(
                "native controller creation is not a direct PVC POST receipt",
            ));
        }
        self.legacy.prepare_receipted(request, operation).await
    }
    // formal: blocked — Require the legacy provisioning receipt before legacy deletion. | Layer 3 typed Home receipt and delete | Keep the existing native refusal and exact original legacy operation. | native_home_tests::native_migration_keeps_same_cluster_legacy_inventory_and_scope_once
    async fn delete_original_home(
        &self,
        original: &HomeProvisionReceipt,
        operation: &str,
    ) -> Result<HomeDeleteReceipt> {
        if self.native(&original.home().request)? {
            return Err(rejected(
                "native controller cleanup cannot use legacy PVC DELETE provenance",
            ));
        }
        self.legacy.delete_original_home(original, operation).await
    }
    // formal: blocked — Require the existing legacy path to observe legacy Home deletion. | Layer 3 typed deletion receipt and provider observation | Retain the native UID-chain refusal and exact original legacy receipt. | native_home_tests::native_migration_keeps_same_cluster_legacy_inventory_and_scope_once
    async fn observe_home_finality(
        &self,
        delete: &HomeDeleteReceipt,
    ) -> Result<HomeFinalityReceipt> {
        if self.native(&delete.original().home().request)? {
            return Err(rejected(
                "native controller finality requires its UID chain",
            ));
        }
        self.legacy.observe_home_finality(delete).await
    }
}
