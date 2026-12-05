//! Warm Pool v2 Layer-3 control trait (`NativePoolControlV2` / `WarmPoolAdapter`).
//!
//! The store and controllers use this Layer 3 port for the following provider operations.
//! - 0-HTTP Watch-backed reads via `PoolReflectorCache`.
//! - Monotonically fenced (`cma/pool-op-fence`) + UID/RV CAS-guarded `reconcile_pool_target_v2`.
//! - Single-pass `claim_and_adopt_once` and physical-quiescence
//!   `delete_aborted_claim_and_confirm_absent`.
//! - O(1) 0-LIST `retire_pool_v2` (Foreground DELETE Pool -> Template; one GET per DELETE while
//!   the Watch cache answers every other pass; never deletes any deployment-scoped static
//!   `cma-netpol-*` `NetworkPolicy`).
use std::sync::Arc;

use kube::api::{Patch, PatchParams, PostParams};
use kube::ResourceExt;
use serde_json::json;
use tokio::sync::Notify;

use super::reflector_cache::{CachedPoolView, PoolReflectorCache};
use super::v2_claim::{AbortedClaimAbsence, DetachedHomeAuthority, V2ClaimRequest};
use super::v2_cleanup::foreground_delete_params;
use super::v2_trace::{PoolReconcileTrace, PoolWriteDecision, ProviderWrite};
use super::{
    api_error, management, model, rejected, unavailable, AgentSandboxConfig, AgentSandboxPools,
    NativePoolBinding, NativePoolPodPolicy, NativePoolSpec, NativePoolStatus, Result,
};
use crate::AdapterError;

/// Monotonic fencing metadata propagated from `WarmPoolTarget.op_lease` (`WP-0`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoolFenceMetadata {
    pub op_id: String,
    pub op_fence: u64,
    pub release_seq: u64,
}

impl PoolFenceMetadata {
    pub fn validate(&self) -> Result<()> {
        if self.op_id.is_empty() || self.op_id.len() > 128 || self.op_fence == 0 {
            return Err(rejected("invalid warm pool v2 fence metadata"));
        }
        Ok(())
    }
}

/// Immutable pool spec, desired replica count, and the monotonically increasing operation fence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoolReconcileSpec {
    pub config_sha256: String,
    pub spec: NativePoolSpec,
    pub pod_policy: NativePoolPodPolicy,
    pub target_replicas: u32,
    pub fence: PoolFenceMetadata,
}

/// Step-wise O(1) removal finality returned by `NativePoolControlV2::retire_pool_v2`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolRemovalStatus {
    /// Foreground DELETE issued on `SandboxWarmPool`; awaiting Pool 404 before Template DELETE.
    PendingPoolDeletion,
    /// Pool is 404; Foreground DELETE issued on `SandboxTemplate`; awaiting Template 404.
    PendingTemplateDeletion,
    /// Both `SandboxWarmPool` and `SandboxTemplate` confirmed gone (0 LISTs), each by an O(1)
    /// GET 404 or by the synced Watch having seen that exact object removed.
    /// The controller can now write the terminal `status = "retired"` tombstone.
    Removed,
}

/// Layer 3 provider port shared by the store, outbox cleanup, and controllers
/// (Reconcilers/Admin/Startup).
#[async_trait::async_trait]
pub trait NativePoolControlV2: Send + Sync {
    // --- 0-HTTP Watch-Backed Reads ---
    fn reflector_cache(&self) -> Option<&PoolReflectorCache>;
    fn select_cached(&self, config_sha256: &str) -> Option<NativePoolBinding>;
    fn get_cached_pool(&self, config_sha256: &str) -> Option<CachedPoolView>;
    fn inventory_cached(&self) -> Option<Vec<NativePoolStatus>>;
    fn watch_changed(&self) -> Option<Arc<Notify>>;

    // --- PoolOp 1 / 3 / 4: Idempotent Static NetPol + Template + Pool Reconcile ---
    /// Reconcile the static policy, template and pool to `req`. Every
    /// implementation records into `trace` each provider mutation it attempts,
    /// before dispatching it, and the decision it reached for the pool.
    async fn reconcile_pool_target_v2(
        &self,
        req: &PoolReconcileSpec,
        trace: &mut PoolReconcileTrace,
    ) -> Result<NativePoolStatus>;

    // --- PoolOp 2 / 6: Single-Pass Claim + Adopt + Detach ---
    async fn claim_and_adopt_once(&self, req: &V2ClaimRequest) -> Result<DetachedHomeAuthority>;

    // Rollback for claim adoption and prepared-buffer work uses `PoolClaimCleanup`.
    async fn delete_aborted_claim_and_confirm_absent(
        &self,
        claim_name: &str,
        expected_claim_key: &str,
        last_known_sandbox_name: Option<&str>,
    ) -> Result<AbortedClaimAbsence>;

    // --- PoolOp 5: O(1) Zero-LIST Pool & Template Removal ---
    async fn retire_pool_v2(
        &self,
        config_sha256: &str,
        expected_pool_uid: Option<&str>,
        expected_template_uid: Option<&str>,
    ) -> Result<PoolRemovalStatus>;
}

/// Short name for the pool controller's provider port.
pub use NativePoolControlV2 as WarmPoolAdapter;

#[async_trait::async_trait]
impl NativePoolControlV2 for AgentSandboxPools {
    fn reflector_cache(&self) -> Option<&PoolReflectorCache> {
        self.reflector.as_deref()
    }

    fn select_cached(&self, config_sha256: &str) -> Option<NativePoolBinding> {
        self.reflector
            .as_deref()
            .and_then(|cache| cache.select_cached(config_sha256))
    }

    fn get_cached_pool(&self, config_sha256: &str) -> Option<CachedPoolView> {
        self.reflector
            .as_deref()
            .and_then(|cache| cache.get_pool(config_sha256))
    }

    fn inventory_cached(&self) -> Option<Vec<NativePoolStatus>> {
        self.reflector
            .as_deref()
            .filter(|cache| cache.is_synced())
            .map(PoolReflectorCache::inventory_cached)
    }

    fn watch_changed(&self) -> Option<Arc<Notify>> {
        self.reflector.as_deref().map(PoolReflectorCache::changed)
    }

    async fn reconcile_pool_target_v2(
        &self,
        req: &PoolReconcileSpec,
        trace: &mut PoolReconcileTrace,
    ) -> Result<NativePoolStatus> {
        if req.target_replicas > 1000 {
            return Err(rejected("native warm pool target exceeds its bound"));
        }
        req.fence.validate()?;
        req.spec.validate()?;
        management::require_canary_target(&req.spec, req.target_replicas)?;
        if !crate::provider_finality::digest(&req.config_sha256) {
            return Err(rejected("invalid warm pool config_sha256"));
        }
        let target_config = AgentSandboxConfig {
            runtime_class: req.pod_policy.runtime_class.clone(),
            service_account: req.pod_policy.service_account.clone(),
            image_pull_secrets: req.pod_policy.image_pull_secrets.clone(),
            template_network_policy: req.pod_policy.template_network_policy.clone(),
            template_fs_group_change_policy: req.pod_policy.fs_group_change_policy,
            ..self.config.clone()
        };
        let computed = model::digest(&target_config, &req.spec)?;
        if computed != req.config_sha256 {
            return Err(rejected(
                "warm pool reconcile config_sha256 does not match spec and pod policy",
            ));
        }
        if req.target_replicas != 0 {
            self.verify_seed(&req.spec.home).await?;
        }
        if let Some(policy) = &req.pod_policy.template_network_policy {
            self.ensure_static_network_policy(policy, trace).await?;
        }

        let desired_template = model::template_v2(&target_config, &req.spec)?;
        let template_name = desired_template.name_any();
        let template = match self
            .templates
            .get_opt(&template_name)
            .await
            .map_err(api_error)?
        {
            Some(existing) => {
                model::verify(&existing, &desired_template)?;
                existing
            }
            None => {
                trace.create_sent(ProviderWrite::TemplateCreate);
                let created = self
                    .templates
                    .create(&PostParams::default(), &desired_template)
                    .await;
                trace.create_answered(ProviderWrite::TemplateCreate, &created);
                match created {
                    Ok(created) => {
                        model::verify(&created, &desired_template)?;
                        created
                    }
                    Err(error) => match self
                        .templates
                        .get_opt(&template_name)
                        .await
                        .map_err(api_error)?
                    {
                        Some(existing) => {
                            model::verify(&existing, &desired_template)?;
                            existing
                        }
                        None => return Err(api_error(error)),
                    },
                }
            }
        };

        let desired_pool = model::pool_with_fence(
            &target_config,
            &req.spec,
            &template,
            req.target_replicas,
            req.fence.op_fence,
        )?;
        let pool_name = desired_pool.name_any();
        let pool = match self.pools.get_opt(&pool_name).await.map_err(api_error)? {
            None => {
                trace.create_sent(ProviderWrite::PoolCreate);
                let created = self
                    .pools
                    .create(&PostParams::default(), &desired_pool)
                    .await;
                trace.create_answered(ProviderWrite::PoolCreate, &created);
                match created {
                    Ok(created) => {
                        model::verify(&created, &desired_pool)?;
                        trace.pool = Some(PoolWriteDecision::Written {
                            pool_uid: created.uid(),
                        });
                        created
                    }
                    Err(error) => match self.pools.get_opt(&pool_name).await.map_err(api_error)? {
                        Some(existing) => {
                            self.verify_existing_pool_or_patch(
                                &target_config,
                                req,
                                &template,
                                existing,
                                &desired_pool,
                                trace,
                            )
                            .await?
                        }
                        None => return Err(api_error(error)),
                    },
                }
            }
            Some(existing) => {
                self.verify_existing_pool_or_patch(
                    &target_config,
                    req,
                    &template,
                    existing,
                    &desired_pool,
                    trace,
                )
                .await?
            }
        };

        management::status(
            management::binding(&target_config, &req.spec, &template, &pool)?,
            &pool,
        )
    }

    async fn claim_and_adopt_once(&self, req: &V2ClaimRequest) -> Result<DetachedHomeAuthority> {
        AgentSandboxPools::claim_and_adopt_once(self, req).await
    }

    async fn delete_aborted_claim_and_confirm_absent(
        &self,
        claim_name: &str,
        expected_claim_key: &str,
        last_known_sandbox_name: Option<&str>,
    ) -> Result<AbortedClaimAbsence> {
        AgentSandboxPools::delete_aborted_claim_and_confirm_absent(
            self,
            claim_name,
            expected_claim_key,
            last_known_sandbox_name,
        )
        .await
    }

    async fn retire_pool_v2(
        &self,
        config_sha256: &str,
        expected_pool_uid: Option<&str>,
        expected_template_uid: Option<&str>,
    ) -> Result<PoolRemovalStatus> {
        if !crate::provider_finality::digest(config_sha256) {
            return Err(rejected("invalid config_sha256 for pool retirement"));
        }
        let pool_name = model::pool_name(config_sha256);
        let template_name = model::template_name(config_sha256);
        // A synced Watch cache answers each pass that has nothing to write, so a retirement
        // costs one GET before each DELETE. Only an observed removal skips a GET.
        let cache = self.reflector.as_deref().filter(|cache| cache.is_synced());

        // Step 1: Delete SandboxWarmPool with Foreground propagation (0 LISTs).
        if !cache.is_some_and(|cache| cache.saw_pool_removed(&pool_name, expected_pool_uid)) {
            let cached_deleting = cache
                .and_then(|cache| cache.get_pool(config_sha256))
                .is_some_and(|view| {
                    view.deleting
                        && expected_pool_uid.is_none_or(|uid| view.status.binding.uid == uid)
                });
            if cached_deleting {
                return Ok(PoolRemovalStatus::PendingPoolDeletion);
            }
            if let Some(pool) = self.pools.get_opt(&pool_name).await.map_err(api_error)? {
                self.verify_retirement_ownership(
                    &pool,
                    expected_pool_uid,
                    "SandboxWarmPool",
                    config_sha256,
                )?;
                if pool.metadata.deletion_timestamp.is_none() {
                    let params = foreground_delete_params(&pool)?;
                    match self.pools.delete(&pool_name, &params).await {
                        Ok(_) => return Ok(PoolRemovalStatus::PendingPoolDeletion),
                        Err(kube::Error::Api(err)) if err.code == 404 => {}
                        Err(kube::Error::Api(err)) if err.code == 412 => {
                            return Err(unavailable(
                                "Kubernetes precondition failed deleting SandboxWarmPool; retry",
                            ));
                        }
                        Err(err) => return Err(api_error(err)),
                    }
                } else {
                    return Ok(PoolRemovalStatus::PendingPoolDeletion);
                }
            }
        }

        // Step 2: Once Pool is 404, delete SandboxTemplate with Foreground propagation (0 LISTs).
        // Static cma-netpol-* NetworkPolicy is NEVER deleted here.
        if !cache
            .is_some_and(|cache| cache.saw_template_removed(&template_name, expected_template_uid))
        {
            if cache.is_some_and(|cache| {
                cache.is_template_deleting(&template_name, expected_template_uid)
            }) {
                return Ok(PoolRemovalStatus::PendingTemplateDeletion);
            }
            if let Some(template) = self
                .templates
                .get_opt(&template_name)
                .await
                .map_err(api_error)?
            {
                self.verify_retirement_ownership(
                    &template,
                    expected_template_uid,
                    "SandboxTemplate",
                    config_sha256,
                )?;
                if template.metadata.deletion_timestamp.is_none() {
                    let params = foreground_delete_params(&template)?;
                    match self.templates.delete(&template_name, &params).await {
                        Ok(_) => return Ok(PoolRemovalStatus::PendingTemplateDeletion),
                        Err(kube::Error::Api(err)) if err.code == 404 => {}
                        Err(kube::Error::Api(err)) if err.code == 412 => {
                            return Err(unavailable(
                                "Kubernetes precondition failed deleting SandboxTemplate; retry",
                            ));
                        }
                        Err(err) => return Err(api_error(err)),
                    }
                } else {
                    return Ok(PoolRemovalStatus::PendingTemplateDeletion);
                }
            }
        }

        // If the Watch cache lags, confirm deletion with at most two direct GETs and no LIST.
        let cache_lags = cache.is_some_and(|cache| {
            !cache.is_pool_absent(&pool_name) || !cache.is_template_absent(&template_name)
        });
        if cache_lags {
            let (pool_check, template_check) = tokio::join!(
                self.pools.get_opt(&pool_name),
                self.templates.get_opt(&template_name),
            );
            if pool_check.map_err(api_error)?.is_some() {
                return Ok(PoolRemovalStatus::PendingPoolDeletion);
            }
            if template_check.map_err(api_error)?.is_some() {
                return Ok(PoolRemovalStatus::PendingTemplateDeletion);
            }
        }

        Ok(PoolRemovalStatus::Removed)
    }
}

impl AgentSandboxPools {
    async fn verify_existing_pool_or_patch(
        &self,
        target_config: &AgentSandboxConfig,
        req: &PoolReconcileSpec,
        template: &kube::api::DynamicObject,
        actual: kube::api::DynamicObject,
        desired_pool: &kube::api::DynamicObject,
        trace: &mut PoolReconcileTrace,
    ) -> Result<kube::api::DynamicObject> {
        let op_fence = req.fence.op_fence;
        let target_replicas = req.target_replicas;
        if actual.metadata.deletion_timestamp.is_some() {
            trace.pool = Some(PoolWriteDecision::RefusedDeleting {
                pool_uid: actual.uid(),
            });
            return Err(AdapterError::NativePoolTargetSuperseded);
        }
        let existing_fence = actual
            .annotations()
            .get(model::POOL_OP_FENCE_ANNOTATION)
            .map(|raw| {
                raw.parse::<u64>()
                    .map_err(|_| AdapterError::NativePoolConfigurationDrift)
            })
            .transpose()?;
        // Refuse a stale operation fence before issuing any Kubernetes writes.
        if let Some(observed_fence) = existing_fence.filter(|current| *current > op_fence) {
            trace.pool = Some(PoolWriteDecision::RefusedStaleFence {
                pool_uid: actual.uid(),
                held_fence: op_fence,
                observed_fence,
            });
            return Err(AdapterError::NativePoolTargetSuperseded);
        }
        let existing_replicas = management::target(&actual)?;
        let baseline = model::pool(target_config, &req.spec, template, existing_replicas)?;
        model::verify(&actual, &baseline)?;

        if existing_fence == Some(op_fence) && existing_replicas == target_replicas {
            trace.pool = Some(PoolWriteDecision::Unchanged {
                pool_uid: actual.uid(),
            });
            return Ok(actual);
        }

        let patch = json!({
            "metadata": {
                "uid": actual.uid(),
                "resourceVersion": actual.resource_version(),
                "annotations": {
                    model::POOL_OP_FENCE_ANNOTATION: op_fence.to_string(),
                }
            },
            "spec": {
                "replicas": target_replicas,
            }
        });
        trace.writes_attempted.push(ProviderWrite::PoolPatch);
        let updated = match self
            .pools
            .patch(
                &actual.name_any(),
                &PatchParams::default(),
                &Patch::Merge(patch),
            )
            .await
        {
            Ok(updated) => updated,
            Err(kube::Error::Api(err)) if err.code == 412 => {
                return Err(unavailable(
                    "Kubernetes precondition failed patching SandboxWarmPool; retry",
                ));
            }
            Err(err) => return Err(api_error(err)),
        };
        if updated.uid() != actual.uid() {
            return Err(AdapterError::NativePoolBindingUidMismatch);
        }
        model::verify(&updated, desired_pool)?;
        trace.pool = Some(PoolWriteDecision::Written {
            pool_uid: updated.uid(),
        });
        Ok(updated)
    }
}
