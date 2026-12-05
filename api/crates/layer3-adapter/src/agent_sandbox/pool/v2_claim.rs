//! Warm Pool v2 single-pass Claim + Adopt + Detach and physical-quiescence abort cleanup.
//!
//! Eliminates legacy repeated GET waves and namespace-wide LISTs:
//! - `claim_and_adopt_once`: validates `runtime-contract == "4"` + static NetPol (0 HTTP via
//!   cache), creates/reuses deterministic `cma-claim-<48-hex>` with `cma/op-id`, `cma/op-fence`
//!   and `cma/pool-claim-key`, waits on a single-object field-selector Watch for
//!   `status.sandbox.name`, fetches Sandbox + PVC concurrently, and publishes
//!   `NATIVE_HOME_ANNOTATION` on Claim + Sandbox concurrently with UID+RV preconditions.
//! - `delete_aborted_claim_and_confirm_absent`: issues `Foreground` DELETE with UID+RV
//!   preconditions and returns `ConfirmedAbsent` ONLY once Claim (and optional assigned
//!   Sandbox/PVC) are confirmed 404 (0 LISTs — Guardrail 3).
use std::time::Duration;

use futures_util::StreamExt;
use kube::api::{DynamicObject, Patch, PatchParams, PostParams, WatchEvent, WatchParams};
use kube::ResourceExt;
use serde_json::json;

use super::{
    api_error, claims, home_origin, model, rejected, static_netpol, unavailable, AgentSandboxPools,
    NativePoolClaim, NativePoolClaimRequest, NativePoolHomeOrigin, Result, NATIVE_HOME_ANNOTATION,
};
use crate::HomeVolumeAttachment;

/// Fencing metadata propagated from `WP-0` (`PoolClaimLease` / `DeterministicKeyTree`)
/// through `WP-2` (`tx_select_pool_and_guard_claim`) into Layer-3 K8s annotations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct V2ClaimFence {
    pub op_id: String,
    pub op_fence: u64,
    /// 64-hex `DeterministicKeyTree::pool_claim_lease_key()`.
    pub claim_key: String,
    /// Full K8s CRD name `format!("cma-claim-{}", DeterministicKeyTree::pool_claim_name(...))`.
    pub claim_name: String,
}

impl V2ClaimFence {
    pub fn validate(&self) -> Result<()> {
        if self.op_id.is_empty()
            || self.op_id.len() > 128
            || self.op_fence == 0
            || !crate::provider_finality::digest(&self.claim_key)
            || !super::super::model::dns_label(&self.claim_name)
        {
            return Err(rejected("invalid warm pool v2 claim fence"));
        }
        Ok(())
    }
}

/// Input contract for `NativePoolControlV2::claim_and_adopt_once`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct V2ClaimRequest {
    pub claim: NativePoolClaimRequest,
    pub fence: V2ClaimFence,
    /// Bounded wait for upstream `ClaimController` to populate `status.sandbox.name`.
    pub bind_timeout: Duration,
}

/// Complete detached home authority returned in a single pass for `WP-2` `Txn-2`
/// (`tx_commit_adoption_and_detach`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetachedHomeAuthority {
    pub origin: NativePoolHomeOrigin,
    pub attachment: HomeVolumeAttachment,
    pub member_resource_version: String,
    pub isolation_profile_sha256: Option<String>,
    /// True when the adopted `Sandbox` already reports Ready at the current generation.
    pub sandbox_ready: bool,
}

/// Physical quiescence proof required by `WP-2` `PoolClaimCleanup` outbox worker
/// BEFORE deleting `pool_claim_leases` and decrementing `active_claims - 1` (Guardrail 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbortedClaimAbsence {
    /// Confirmed 404 on `SandboxClaim` (and any known owned `Sandbox` / `PVC`).
    ConfirmedAbsent,
    /// `Foreground` deletion issued or still terminating; caller MUST retry and NOT decrement.
    StillTerminating,
}

impl AgentSandboxPools {
    /// Single-pass Warm Pool v2 Claim + Adopt + Detach (0 LISTs, 0 Template/Pool GETs).
    pub async fn claim_and_adopt_once(
        &self,
        req: &V2ClaimRequest,
    ) -> Result<DetachedHomeAuthority> {
        req.fence.validate()?;
        req.claim.validate()?;
        // Fresh Warm Pool v2 claims strictly enforce current runtime-contract (v4) and layout.
        req.claim.pool.spec.validate()?;
        if !req.claim.home.policy.is_native_vct() {
            return Err(rejected(
                "warm pool v2 claim_and_adopt_once requires native VCT home policy",
            ));
        }
        let expected_name = home_origin::v2_claim_name(
            &self.config.deployment,
            &req.claim.home.sandbox_id,
            req.claim.runtime_generation,
        );
        if req.fence.claim_name != expected_name {
            return Err(rejected(
                "warm pool v2 claim_name does not match deterministic claim key",
            ));
        }
        self.verify_static_network_policy(&req.claim.pool.pod_policy)
            .await?;

        let desired = model::claim_v2(&self.config, &req.claim, &req.fence)?;
        let created_or_existing = match self.claims.create(&PostParams::default(), &desired).await {
            Ok(obj) => obj,
            Err(error) => match self
                .claims
                .get_opt(&req.fence.claim_name)
                .await
                .map_err(api_error)?
            {
                Some(existing) => existing,
                None => return Err(api_error(error)),
            },
        };
        verify_v2_claim(&created_or_existing, &desired, &req.fence.claim_key)?;
        // FP2: qualification builds may hold the verified Claim before adoption.
        #[cfg(feature = "qualification-hooks")]
        {
            crate::warm_pool_qualification::claim_created(
                crate::warm_pool_qualification::CreatedClaim {
                    claim_key: &req.fence.claim_key,
                    claim_name: &req.fence.claim_name,
                    claim_uid: created_or_existing
                        .metadata
                        .uid
                        .as_deref()
                        .unwrap_or_default(),
                    sandbox_id: &req.claim.home.sandbox_id,
                    pool_id: &req.claim.pool.config_sha256,
                    op_id: &req.fence.op_id,
                    op_fence: req.fence.op_fence,
                },
            )
            .await;
        }

        let (current, claim_obj) = match claims::receipt(&req.claim, &created_or_existing)? {
            receipt if receipt.sandbox_name.is_some() => (receipt, created_or_existing),
            _ => {
                self.wait_claim_assigned(
                    &req.claim,
                    created_or_existing,
                    &desired,
                    &req.fence.claim_key,
                    req.bind_timeout,
                )
                .await?
            }
        };

        let sandbox_name = current
            .sandbox_name
            .as_deref()
            .ok_or_else(|| unavailable("native v2 claim has no assigned Sandbox"))?;
        let volume_name = format!("home-{sandbox_name}");
        let (member_res, volume_res) = tokio::join!(
            self.members.get(sandbox_name),
            self.volumes.get(&volume_name)
        );
        let member = member_res.map_err(api_error)?;
        self.member_owned(&member, &current)?;
        let volume = volume_res.map_err(api_error)?;

        let origin = if let Some(encoded) = claim_obj.annotations().get(NATIVE_HOME_ANNOTATION) {
            serde_json::from_str::<NativePoolHomeOrigin>(encoded)
                .map_err(|_| rejected("invalid native v2 home origin"))?
        } else {
            NativePoolHomeOrigin {
                claim: current.clone(),
                sandbox_uid: member
                    .uid()
                    .ok_or_else(|| rejected("native Sandbox UID missing"))?,
                pvc_uid: volume
                    .uid()
                    .ok_or_else(|| rejected("native PVC UID missing"))?,
            }
        };
        origin.validate_for(
            &self.config.namespace,
            &self.config.deployment,
            &req.claim.home,
        )?;
        if origin.claim.uid != current.uid
            || origin.claim.name != current.name
            || origin.claim.sandbox_name != current.sandbox_name
        {
            return Err(rejected("native v2 claim authority changed"));
        }

        let static_view = self.clone().with_static_network_policy_mode(true);
        static_view.member_spec(&member, &origin, false)?;
        self.validate_native_volume(&volume, &origin)?;

        let encoded =
            serde_json::to_string(&origin).map_err(|_| rejected("invalid native v2 origin"))?;
        let claim_needs_patch =
            claim_obj.annotations().get(NATIVE_HOME_ANNOTATION) != Some(&encoded);
        let member_needs_patch = member.annotations().get(NATIVE_HOME_ANNOTATION) != Some(&encoded);

        let claim_fut = async {
            if !claim_needs_patch {
                return Ok::<DynamicObject, crate::AdapterError>(claim_obj.clone());
            }
            let updated = self
                .claims
                .patch(
                    &current.name,
                    &PatchParams::default(),
                    &Patch::Merge(json!({
                        "metadata": {
                            "uid": claim_obj.uid(),
                            "resourceVersion": claim_obj.resource_version(),
                            "annotations": { NATIVE_HOME_ANNOTATION: &encoded }
                        }
                    })),
                )
                .await
                .map_err(api_error)?;
            if updated.uid() != claim_obj.uid()
                || updated.annotations().get(NATIVE_HOME_ANNOTATION) != Some(&encoded)
            {
                return Err(rejected("native v2 claim did not retain home authority"));
            }
            Ok(updated)
        };
        let member_fut = async {
            if !member_needs_patch {
                return Ok::<DynamicObject, crate::AdapterError>(member.clone());
            }
            let updated = self
                .members
                .patch(
                    sandbox_name,
                    &PatchParams::default(),
                    &Patch::Merge(json!({
                        "metadata": {
                            "uid": member.uid(),
                            "resourceVersion": member.resource_version(),
                            "annotations": { NATIVE_HOME_ANNOTATION: &encoded }
                        }
                    })),
                )
                .await
                .map_err(api_error)?;
            self.member_owned(&updated, &current)?;
            if updated.uid() != member.uid()
                || !static_view.member_spec(&updated, &origin, false)?
            {
                return Err(rejected("native v2 Sandbox did not retain home authority"));
            }
            Ok(updated)
        };
        let (claim_patched, member_patched) = tokio::join!(claim_fut, member_fut);
        claim_patched?;
        let member_updated = member_patched?;

        let attachment = self.native_attachment(&origin, &volume)?;
        let isolation_profile_sha256 = req
            .claim
            .pool
            .pod_policy
            .template_network_policy
            .as_ref()
            .map(static_netpol::isolation_profile_sha256)
            .transpose()?;
        let member_resource_version = member_updated
            .resource_version()
            .ok_or_else(|| rejected("native Sandbox resourceVersion missing"))?;
        let sandbox_ready = super::super::model::ready(&member_updated);

        Ok(DetachedHomeAuthority {
            origin,
            attachment,
            member_resource_version,
            isolation_profile_sha256,
            sandbox_ready,
        })
    }

    async fn wait_claim_assigned(
        &self,
        request: &NativePoolClaimRequest,
        initial: DynamicObject,
        desired: &DynamicObject,
        expected_claim_key: &str,
        bind_timeout: Duration,
    ) -> Result<(NativePoolClaim, DynamicObject)> {
        let claim_name = initial.name_any();
        let expected_uid = initial
            .uid()
            .ok_or_else(|| rejected("native v2 claim UID missing"))?;
        let mut last_rv = initial.resource_version().unwrap_or_default();
        let field_selector = format!("metadata.name={claim_name}");
        let timeout_secs = bind_timeout.as_secs().clamp(1, 290) as u32;

        let wait_fut = async {
            loop {
                let wp = WatchParams::default()
                    .fields(&field_selector)
                    .timeout(timeout_secs);
                match self.claims.watch(&wp, &last_rv).await {
                    Ok(stream) => {
                        tokio::pin!(stream);
                        while let Some(item) = stream.next().await {
                            match item {
                                Ok(WatchEvent::Added(obj) | WatchEvent::Modified(obj)) => {
                                    if obj.uid().as_deref() != Some(expected_uid.as_str()) {
                                        return Err(rejected(
                                            "native v2 claim UID changed while waiting for binding",
                                        ));
                                    }
                                    verify_v2_claim(&obj, desired, expected_claim_key)?;
                                    if let Some(rv) =
                                        obj.resource_version().filter(|v| !v.is_empty())
                                    {
                                        last_rv = rv;
                                    }
                                    let receipt = claims::receipt(request, &obj)?;
                                    if receipt.sandbox_name.is_some() {
                                        return Ok((receipt, obj));
                                    }
                                }
                                Ok(WatchEvent::Deleted(_)) => {
                                    return Err(unavailable(
                                        "native v2 claim deleted before Sandbox assignment",
                                    ));
                                }
                                Ok(WatchEvent::Bookmark(bm)) => {
                                    if !bm.metadata.resource_version.is_empty() {
                                        last_rv = bm.metadata.resource_version;
                                    }
                                }
                                Ok(WatchEvent::Error(status)) => {
                                    if status.code == 410 {
                                        last_rv.clear();
                                    }
                                    break;
                                }
                                Err(_) => break,
                            }
                        }
                    }
                    Err(kube::Error::Api(status)) if status.code == 410 => {
                        last_rv.clear();
                    }
                    Err(_) => {}
                }
                // Single-object GET reconciliation before re-opening the field-selected Watch.
                let Some(current) = self.claims.get_opt(&claim_name).await.map_err(api_error)?
                else {
                    return Err(unavailable("native v2 claim disappeared before binding"));
                };
                if current.uid().as_deref() != Some(expected_uid.as_str()) {
                    return Err(rejected("native v2 claim UID changed during wait"));
                }
                verify_v2_claim(&current, desired, expected_claim_key)?;
                if let Some(rv) = current.resource_version().filter(|v| !v.is_empty()) {
                    last_rv = rv;
                }
                let receipt = claims::receipt(request, &current)?;
                if receipt.sandbox_name.is_some() {
                    return Ok((receipt, current));
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };

        tokio::time::timeout(bind_timeout, wait_fut)
            .await
            .map_err(|_| unavailable("native v2 claim timed out waiting for Sandbox assignment"))?
    }
}

fn verify_v2_claim(
    actual: &DynamicObject,
    desired: &DynamicObject,
    expected_claim_key: &str,
) -> Result<()> {
    claims::verify_claim(actual, desired)?;
    if actual
        .annotations()
        .get(model::CLAIM_KEY_ANNOTATION)
        .map(String::as_str)
        != Some(expected_claim_key)
    {
        return Err(rejected("native v2 claim key mismatch on existing claim"));
    }
    Ok(())
}
