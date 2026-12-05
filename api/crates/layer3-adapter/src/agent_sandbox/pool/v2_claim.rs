//! Warm Pool v2 single-pass Claim + Adopt + Detach and physical-quiescence abort cleanup.
//!
//! Eliminates legacy repeated GET waves and namespace-wide LISTs:
//! - `claim_and_adopt_once`: validates `runtime-contract == "4"` + static NetPol (0 HTTP via
//!   cache), creates/reuses deterministic `cma-claim-<48-hex>` with `cma/op-id`, `cma/op-fence`
//!   and `cma/pool-claim-key`, waits on a single-object field-selector Watch for
//!   `status.sandbox.name`, fetches Sandbox + PVC concurrently, and publishes
//!   `NATIVE_HOME_ANNOTATION` on Claim + Sandbox with UID+RV preconditions.
//! - `delete_aborted_claim_and_confirm_absent`: issues `Foreground` DELETE with UID+RV
//!   preconditions and returns `ConfirmedAbsent` ONLY once Claim (and optional assigned
//!   Sandbox/PVC) are confirmed absent by 404 responses, without any LIST calls.
use std::time::Duration;

use futures_util::StreamExt;
use kube::api::{DynamicObject, PostParams, WatchEvent, WatchParams};
use kube::ResourceExt;

use super::{
    api_error, claims, home_origin, model, rejected, static_netpol, unavailable, AgentSandboxPools,
    NativePoolClaim, NativePoolClaimRequest, NativePoolHomeOrigin, Result, NATIVE_HOME_ANNOTATION,
};
use crate::HomeVolumeAttachment;

mod home_annotation;
use home_annotation::{
    decode_home_origin, home_authority_conflict, patch_home_origin, HomeAnnotationTarget,
};

/// Copy the durable lease fence and deterministic claim key
/// through `tx_select_pool_and_guard_claim` into Layer 3 Kubernetes annotations.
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

/// Complete detached home authority returned in one pass for the adoption transaction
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

/// Durable identity checkpoint recorded BEFORE deleting an aborted Claim so a
/// subsequent 404 cannot lose the assigned Sandbox, Pod, or PVC identities.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AbortedClaimCheckpoint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pvc_uid: Option<String>,
}

/// The `PoolClaimCleanup` outbox worker requires this proof of provider object absence
/// before deleting the claim lease and decrementing `active_claims`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AbortedClaimAbsence {
    /// Confirmed 404 on `SandboxClaim` and every checkpointed descendant (`Sandbox`, `Pod`, `PVC`).
    ConfirmedAbsent {
        observed_claim_uid: Option<String>,
    },
    /// `Foreground` deletion issued or still terminating; caller MUST retry and NOT decrement.
    StillTerminating,
    /// Caller MUST durably persist this checkpoint BEFORE re-invoking deletion.
    NeedsCheckpoint(AbortedClaimCheckpoint),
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
        let recorded = match req.claim.home.scope.as_ref() {
            Some(scope) => super::super::allocation_dispatch::recorded_post(
                &req.claim.home.sandbox_id,
                req.claim.runtime_generation,
                scope,
                crate::create_allocation::AllocationResource::Claim,
                &desired,
            )?,
            None => None,
        };
        let created_or_existing = match recorded {
            Some(post) => {
                super::super::allocation_dispatch::create(
                    &self.claims,
                    &desired,
                    post,
                    async |desired| super::super::allocation_dispatch::send_once(&self.claims, desired).await,
                    |actual, desired| verify_v2_claim(actual, desired, &req.fence.claim_key),
                )
                .await?
            }
            None => {
                let obj = match self.claims.create(&PostParams::default(), &desired).await {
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
                verify_v2_claim(&obj, &desired, &req.fence.claim_key)?;
                obj
            }
        };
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
        self.verify_v2_member_owner(&member, &current)?;
        let volume = volume_res.map_err(api_error)?;

        let observed_origin = NativePoolHomeOrigin::new(
            current.clone(),
            member
                .uid()
                .ok_or_else(|| rejected("native Sandbox UID missing"))?,
            volume
                .uid()
                .ok_or_else(|| rejected("native PVC UID missing"))?,
        );
        let mut recorded = None;
        for object in [&claim_obj, &member] {
            if let Some(encoded) = object.annotations().get(NATIVE_HOME_ANNOTATION) {
                let origin = decode_home_origin(encoded, &observed_origin)?;
                recorded.get_or_insert((encoded.clone(), origin));
            }
        }
        let (encoded, origin) = match recorded {
            Some(recorded) => recorded,
            None => (
                serde_json::to_string(&observed_origin)
                    .map_err(|_| rejected("invalid native v2 origin"))?,
                observed_origin,
            ),
        };
        origin.validate_for(
            &self.config.namespace,
            &self.config.deployment,
            &req.claim.home,
        )?;

        let static_view = self.clone().with_static_network_policy_mode(true);
        static_view.member_spec(&member, &origin, false)?;
        self.validate_native_volume(&volume, &origin)?;

        let admitted_fence = [
            model::CLAIM_OP_ID_ANNOTATION,
            model::CLAIM_OP_FENCE_ANNOTATION,
        ]
        .map(|key| (key, claim_obj.annotations().get(key).cloned()));
        // The Claim is the publication point. A status race may change the
        // snapshot version while another attempt publishes the same authority.
        let claim_patched = patch_home_origin(
            &self.claims,
            claim_obj,
            &encoded,
            &origin,
            HomeAnnotationTarget::Claim,
            |claim| {
                verify_v2_claim(claim, &desired, &req.fence.claim_key)?;
                let observed = claims::receipt(&req.claim, claim)?;
                if observed.sandbox_name != current.sandbox_name
                    || admitted_fence
                        .iter()
                        .any(|(key, expected)| claim.annotations().get(*key) != expected.as_ref())
                {
                    return Err(home_authority_conflict(
                        "native v2 claim assignment or fence changed",
                    ));
                }
                Ok(())
            },
        )
        .await?;
        let encoded = claim_patched
            .annotations()
            .get(NATIVE_HOME_ANNOTATION)
            .ok_or_else(|| unavailable("native v2 Claim Home annotation is not visible"))?;
        let origin = decode_home_origin(encoded, &origin)?;
        let member_updated = patch_home_origin(
            &self.members,
            member,
            encoded,
            &origin,
            HomeAnnotationTarget::Sandbox,
            |member| {
                self.verify_v2_member_owner(member, &current)?;
                static_view.member_spec(member, &origin, false)?;
                Ok(())
            },
        )
        .await?;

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

    fn verify_v2_member_owner(
        &self,
        member: &DynamicObject,
        claim: &NativePoolClaim,
    ) -> Result<()> {
        let references = member
            .metadata
            .owner_references
            .as_deref()
            .unwrap_or_default();
        if references.iter().any(|owner| {
            owner.api_version == super::API_VERSION
                && owner.kind == "SandboxClaim"
                && owner.controller == Some(true)
                && !owner.uid.is_empty()
                && owner.uid != claim.uid
        }) {
            return Err(home_authority_conflict(
                "native v2 Sandbox is controlled by a different Claim UID",
            ));
        }
        self.member_owned(member, claim)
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
                                    verify_binding_uid(&obj, &expected_uid)?;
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
                                // Re-read by name to distinguish absence from a confirmed replacement.
                                Ok(WatchEvent::Deleted(_)) => break,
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
                verify_binding_uid(&current, &expected_uid)?;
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

fn verify_binding_uid(claim: &DynamicObject, expected_uid: &str) -> Result<()> {
    match claim.metadata.uid.as_deref().filter(|uid| !uid.is_empty()) {
        Some(uid) if uid == expected_uid => Ok(()),
        Some(_) => Err(home_authority_conflict(
            "native v2 Claim UID changed while waiting for binding",
        )),
        None => Err(rejected(
            "native v2 claim UID missing while waiting for binding",
        )),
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
        return Err(home_authority_conflict(
            "native v2 claim key mismatch on existing claim",
        ));
    }
    Ok(())
}
