//! Recover late effects after a worker loses its database lease. Claims and
//! retained PVCs carry durable original authority before orphan cleanup starts.
use cma_sandbox_contract::inventory_cursor::InventoryCursor;
use crate::{
    native_reconciliation::{read_legacy_origin, retain_reclaimed_claim},
    reconciliation_policy::{reconcile_claim_identity, reconcile_retained_identity},
};

use super::{
    api_error, rejected, AgentSandboxPools, NativePoolClaim, NativePoolCleanup,
    NativePoolHomeOrigin, NativePoolMember, Result,
};

impl AgentSandboxPools {
    // formal: blocked — Drain the original cursor before publishing Claim inventory. | Layer 3 inventory cursor and async provider reads | Retain the zero-LIST refusal and return only the complete result or its original error. | sandbox_census::tests::zero_list_mode_keeps_sandbox_census_working_while_blocking_claim_inventory
    pub async fn inventory_claims(&self) -> Result<Vec<NativePoolClaim>> {
        let mut cursor = self.claim_inventory_cursor();
        loop {
            if let Some(items) = cursor.advance().await? {
                return Ok(items);
            }
        }
    }

    // formal: no decision — Construct the original Layer 3 inventory cursor over the cloned client.
    pub fn claim_inventory_cursor(&self) -> Box<dyn InventoryCursor<NativePoolClaim>> {
        Box::new(super::claim_inventory::Cursor::new(self.clone()))
    }

    /// Caller has freshly established that this request has no live database
    /// owner. Freeze discovered member identities on the original claim first.
    // formal: blocked — Decode and plan the original typed Claim and run existing cleanup only once retained. | Layer 3 retained authority, Serde and cleanup effects | Keep the original request comparison and original Claim name and UID before any plan may reach cleanup. | cleanup_tests::late_orphan_claim_persists_cleanup_authority_and_retained_pvc_still_waits_for_pods
    pub async fn reclaim_claim(&self, original: &NativePoolClaim) -> Result<()> {
        if let Some(plan) = retain_reclaimed_claim(
            &self.claims,
            &original.name,
            &original.uid,
            |encoded| {
                if let Some(encoded) = encoded {
                    let plan: NativePoolCleanup = serde_json::from_str(encoded)
                        .map_err(|_| rejected("invalid native cleanup record"))?;
                    if plan.request != original.request
                        || !reconcile_claim_identity(
                            plan.claim
                                .as_ref()
                                .map(|claim| (claim.name.as_str(), claim.uid.as_str())),
                            &original.name,
                            &original.uid,
                        )
                    {
                        return Err(rejected("native cleanup record belongs to another claim"));
                    }
                    Ok(plan)
                } else {
                    Ok(NativePoolCleanup {
                        request: original.request.clone(),
                        claim: Some(original.clone()),
                        members: vec![],
                    })
                }
            },
            |initial| async move { self.plan_cleanup(&initial).await },
            api_error,
            rejected,
        )
        .await?
        {
            self.cleanup(&plan).await?;
        }
        Ok(())
    }

    // formal: blocked — Recover cleanup authority through the original native or legacy typed Home path. | Layer 3 Home receipt and provider validation | Native VCT requires retained member and PVC authority; legacy uses the original storage and detached origin. | native_home_tests::native_cleanup_waits_for_controller_gc_and_rejects_same_name_replacement
    pub async fn cleanup_retained_home(&self, home: &super::HomeVolumeAttachment) -> Result<()> {
        home.validate_for(&home.request.sandbox_id)?;
        if home.request.policy.is_native_vct() {
            let origin = home
                .receipt
                .native_authority
                .as_deref()
                .ok_or_else(|| rejected("native home authority is missing"))?;
            origin.validate_for(
                &self.config.namespace,
                &self.config.deployment,
                &home.request,
            )?;
            let plan = NativePoolCleanup {
                request: origin.claim.request.clone(),
                claim: Some(origin.claim.clone()),
                members: vec![NativePoolMember {
                    name: origin.claim.sandbox_name.clone().unwrap(),
                    uid: origin.sandbox_uid.clone(),
                    pvc_uid: Some(origin.pvc_uid.clone()),
                }],
            };
            return self.cleanup(&plan).await;
        }
        let Some(origin): Option<NativePoolHomeOrigin> = read_legacy_origin(
            &self.volumes,
            &home.receipt.storage_reference,
            &home.receipt.storage_generation,
            api_error,
            rejected,
        )
        .await?
        else {
            return Ok(());
        };
        origin.validate_for(
            &self.config.namespace,
            &self.config.deployment,
            &home.request,
        )?;
        if !reconcile_retained_identity(
            &origin.storage_reference()?,
            &origin.pvc_uid,
            &home.receipt.storage_reference,
            &home.receipt.storage_generation,
        ) {
            return Err(rejected("native retained home identity changed"));
        }
        let plan = NativePoolCleanup {
            request: origin.claim.request.clone(),
            members: vec![NativePoolMember {
                pvc_uid: None,
                name: origin.claim.sandbox_name.clone().unwrap(),
                uid: origin.sandbox_uid,
            }],
            claim: Some(origin.claim),
        };
        // These identities were recorded on the PVC before detaching it. If an
        // additional member appears, claim reconciliation must persist that plan.
        self.cleanup(&plan).await
    }
}
