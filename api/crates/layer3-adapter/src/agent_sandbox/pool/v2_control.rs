//! Warm Pool v2 Layer-3 control trait.
//!
//! The store and controllers use this Layer 3 port for the following provider operations.
//! - 0-HTTP Watch-backed reads via `PoolReflectorCache`.
//! - Monotonically fenced (`cma/pool-op-fence`) + UID/RV CAS-guarded `reconcile_pool_target_v2`.
//! - Single-pass `claim_and_adopt_once` and physical-quiescence
//!   `delete_aborted_claim_and_confirm_absent`.
//! - O(1) 0-LIST `retire_pool_v2` (Foreground DELETE Pool -> Template; 0 GETs for cached Pool
//!   DELETE and 1 GET for Template DELETE while the Watch cache answers every other pass; never
//!   deletes any deployment-scoped static `cma-netpol-*` `NetworkPolicy`).
use std::sync::Arc;

use cma_sandbox_adapter::{
    management_observation::{
        confirm_pool_removal, delete_cached_pool_definition, observe_reconcile_pool_definition,
        read_live_pool_pair,
    },
    management_target_policy::{
        bound_zero_status, cached_pool_retirement, pool_reconcile_fence_valid, pool_watch_requires_get, BoundPoolIdentity,
        CachedPoolDelete, CachedPoolRetirement,
    },
};
use kube::api::PostParams;
use kube::ResourceExt;
use tokio::sync::Notify;

use super::reflector_cache::{CachedPoolView, PoolReflectorCache};
use super::v2_claim::{
    AbortedClaimAbsence, AbortedClaimCheckpoint, DetachedHomeAuthority, V2ClaimRequest,
};
use super::v2_trace::{PoolReconcileTrace, PoolWriteDecision, ProviderWrite};
use super::{
    api_error, management, model, rejected, AgentSandboxConfig, AgentSandboxPools,
    NativePoolBinding, NativePoolPodPolicy, NativePoolSpec, NativePoolStatus, Result,
};

mod ops;

/// Monotonic fencing metadata propagated from `WarmPoolTarget.op_lease` (`WP-0`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoolFenceMetadata {
    pub op_id: String,
    pub op_fence: u64,
    pub release_seq: u64,
}

impl PoolFenceMetadata {
    // formal: blocked — Validate the original fence and operation ID byte count. | Layer 3 typed refusal and operation ID bytes | Preserve the existing error with the actual byte count and fence. | agent_sandbox::pool::reflector_cache_tests::v2_reconcile_uses_synchronized_absence_and_validates_fence_before_io
    pub fn validate(&self) -> Result<()> {
        if !pool_reconcile_fence_valid(self.op_id.len(), self.op_fence) {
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

pub use cma_sandbox_adapter::management_target_policy::PoolRemovalStatus;

/// Layer 3 provider port shared by the store, outbox cleanup, and controllers
/// (Reconcilers/Admin/Startup).
#[async_trait::async_trait]
pub trait NativePoolControlV2: Send + Sync {
    // --- 0-HTTP Watch-Backed Reads ---
    fn reflector_cache(&self) -> Option<&PoolReflectorCache>;
    fn select_cached(&self, config_sha256: &str) -> Option<NativePoolBinding>;
    /// Controller observation, including replica counts and fence when a pool or its template is terminating.
    fn get_cached_pool(&self, config_sha256: &str) -> Option<CachedPoolView>;
    fn inventory_cached(&self) -> Option<Vec<NativePoolStatus>>;
    fn watch_changed(&self) -> Option<Arc<Notify>>;

    /// Confirm current-generation zero on the named, live pool and template.
    async fn confirm_bound_zero(&self, binding: &NativePoolBinding) -> Result<bool>;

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
        checkpoint: &AbortedClaimCheckpoint,
    ) -> Result<AbortedClaimAbsence>;

    // --- PoolOp 5: O(1) Zero-LIST Pool & Template Removal ---
    async fn retire_pool_v2(
        &self,
        config_sha256: &str,
        expected_pool_uid: Option<&str>,
        expected_template_uid: Option<&str>,
    ) -> Result<PoolRemovalStatus>;
}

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

    // formal: blocked — Confirm zero on the original live binding. | Kubernetes named reads, typed cached pool verification and separate complete spec and Pod policy comparisons | Preserve provider and verification errors. Require the same binding, current generation and both zero counts. | agent_sandbox::pool::v2_claim_tests::live_zero_confirmation_requires_the_current_generation_and_both_uids
    async fn confirm_bound_zero(&self, binding: &NativePoolBinding) -> Result<bool> {
        let Some((pool, template)) = read_live_pool_pair(
            &self.pools,
            &self.templates,
            &binding.name,
            &binding.template_name,
        )
        .await
        .map_err(api_error)?
        else {
            return Ok(false);
        };
        let status = super::discovery::verify_cached_pool(&self.config, &pool, Some(&template))?;
        let actual = &status.binding;
        Ok(bound_zero_status(
            BoundPoolIdentity {
                pool_name: &binding.name,
                pool_uid: &binding.uid,
                template_name: &binding.template_name,
                template_uid: &binding.template_uid,
                config_digest: &binding.config_sha256,
            },
            BoundPoolIdentity {
                pool_name: &actual.name,
                pool_uid: &actual.uid,
                template_name: &actual.template_name,
                template_uid: &actual.template_uid,
                config_digest: &actual.config_sha256,
            },
            actual.spec == binding.spec,
            actual.pod_policy == binding.pod_policy,
            status.observed,
            status.desired_replicas,
            status.ready_replicas,
        ))
    }

    // formal: blocked — Reconcile the exact original template and pool in provider order. | Kubernetes named observations, trace recording and typed configuration rendering | Preserve synchronized absence versus a needed read before the original named write path. | agent_sandbox::pool::reflector_cache_tests::v2_reconcile_uses_synchronized_absence_and_validates_fence_before_io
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
        let (existing_template, _) = observe_reconcile_pool_definition(
            &self.templates,
            &template_name,
            self.reflector
                .as_deref()
                .and_then(|cache| cache.synced_template(&template_name)),
        )
        .await
        .map_err(api_error)?;
        let template = match existing_template {
            Some(existing) => existing,
            None => {
                trace.create_sent(ProviderWrite::TemplateCreate);
                let created = self
                    .templates
                    .create(&PostParams::default(), &desired_template)
                    .await;
                trace.create_answered(
                    ProviderWrite::TemplateCreate,
                    crate::agent_sandbox::create_outcome::outcome(
                        cma_sandbox_adapter::CreatePolicy::Pool,
                        &created,
                    ),
                );
                match created {
                    Ok(created) => created,
                    Err(error) => self
                        .templates
                        .get_opt(&template_name)
                        .await
                        .map_err(api_error)?
                        .ok_or_else(|| api_error(error))?,
                }
            }
        };
        model::verify(&template, &desired_template)?;

        let desired_pool = model::pool_with_fence(
            &target_config,
            &req.spec,
            &template,
            req.target_replicas,
            req.fence.op_fence,
        )?;
        let pool_name = desired_pool.name_any();
        let (existing_pool, pool_from_cache) = observe_reconcile_pool_definition(
            &self.pools,
            &pool_name,
            self.reflector
                .as_deref()
                .and_then(|cache| cache.synced_pool(&pool_name)),
        )
        .await
        .map_err(api_error)?;
        let pool = match existing_pool {
            Some(existing) => {
                self.verify_existing_pool_or_patch(
                    &target_config,
                    req,
                    &template,
                    existing,
                    &desired_pool,
                    trace,
                    pool_from_cache,
                )
                .await?
            }
            None => {
                trace.create_sent(ProviderWrite::PoolCreate);
                let created = self
                    .pools
                    .create(&PostParams::default(), &desired_pool)
                    .await;
                trace.create_answered(
                    ProviderWrite::PoolCreate,
                    crate::agent_sandbox::create_outcome::outcome(
                        cma_sandbox_adapter::CreatePolicy::Pool,
                        &created,
                    ),
                );
                match created {
                    Ok(created) => {
                        model::verify(&created, &desired_pool)?;
                        trace.pool = Some(PoolWriteDecision::Written {
                            pool_uid: created.uid(),
                        });
                        created
                    }
                    Err(error) => {
                        let existing = self
                            .pools
                            .get_opt(&pool_name)
                            .await
                            .map_err(api_error)?
                            .ok_or_else(|| api_error(error))?;
                        self.verify_existing_pool_or_patch(
                            &target_config,
                            req,
                            &template,
                            existing,
                            &desired_pool,
                            trace,
                            false,
                        )
                        .await?
                    }
                }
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
        checkpoint: &AbortedClaimCheckpoint,
    ) -> Result<AbortedClaimAbsence> {
        AgentSandboxPools::delete_aborted_claim_and_confirm_absent(
            self,
            claim_name,
            expected_claim_key,
            checkpoint,
        )
        .await
    }

    // formal: blocked — Retire the original pool and template in order and confirm absence. | Kubernetes Watch, named GET and authenticated foreground DELETE | Use Cache and UID witnesses for each original definition, falling back to the exact named reads when needed. | agent_sandbox::pool::reflector_cache_tests::v2_retirement_never_trusts_absence_the_watch_did_not_observe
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
        // A synced Watch cache can provide a verified UID for a foreground DELETE.
        // The named read and UID/resource-version DELETE handle a cached precondition refusal.
        let cache = self.reflector.as_deref().filter(|cache| cache.is_synced());

        // Step 1: Delete SandboxWarmPool with Foreground propagation (0 LISTs).
        if !cache.is_some_and(|c| c.saw_pool_removed(&pool_name, expected_pool_uid)) {
            let cached = match cache.and_then(|cache| cache.get_pool(config_sha256)) {
                Some(view) => match cached_pool_retirement(
                    expected_pool_uid,
                    Some(&view.status.binding.uid),
                    view.deleting,
                ) {
                    CachedPoolRetirement::Pending => CachedPoolDelete::Pending,
                    CachedPoolRetirement::Delete(uid) => {
                        delete_cached_pool_definition(&self.pools, &pool_name, uid)
                            .await
                            .map_err(api_error)?
                    }
                    CachedPoolRetirement::ReadLive => CachedPoolDelete::ReadLive,
                },
                None => CachedPoolDelete::ReadLive,
            };
            match cached {
                CachedPoolDelete::Pending => return Ok(PoolRemovalStatus::PendingPoolDeletion),
                CachedPoolDelete::Absent => {}
                CachedPoolDelete::ReadLive => {
                    if self
                        .retire_def(
                            &self.pools,
                            &pool_name,
                            expected_pool_uid,
                            "SandboxWarmPool",
                            config_sha256,
                        )
                        .await?
                    {
                        return Ok(PoolRemovalStatus::PendingPoolDeletion);
                    }
                }
            }
        }

        // Step 2: Once Pool is 404, delete SandboxTemplate with Foreground propagation (0 LISTs).
        // Static cma-netpol-* NetworkPolicy is NEVER deleted here.
        if !cache.is_some_and(|c| c.saw_template_removed(&template_name, expected_template_uid)) {
            if cache.is_some_and(|c| c.is_template_deleting(&template_name, expected_template_uid))
            {
                return Ok(PoolRemovalStatus::PendingTemplateDeletion);
            }
            let cached =
                match cache.and_then(|cache| cache.synced_template(&template_name).flatten()) {
                    Some(template) => {
                        self.verify_retirement_ownership(
                            &template,
                            expected_template_uid,
                            "SandboxTemplate",
                            config_sha256,
                        )?;
                        match cached_pool_retirement(
                            expected_template_uid,
                            template.metadata.uid.as_deref(),
                            template.metadata.deletion_timestamp.is_some(),
                        ) {
                            CachedPoolRetirement::Pending => CachedPoolDelete::Pending,
                            CachedPoolRetirement::Delete(uid) => {
                                delete_cached_pool_definition(&self.templates, &template_name, uid)
                                    .await
                                    .map_err(api_error)?
                            }
                            CachedPoolRetirement::ReadLive => CachedPoolDelete::ReadLive,
                        }
                    }
                    None => CachedPoolDelete::ReadLive,
                };
            match cached {
                CachedPoolDelete::Pending => return Ok(PoolRemovalStatus::PendingTemplateDeletion),
                CachedPoolDelete::Absent => {}
                CachedPoolDelete::ReadLive => {
                    if self
                        .retire_def(
                            &self.templates,
                            &template_name,
                            expected_template_uid,
                            "SandboxTemplate",
                            config_sha256,
                        )
                        .await?
                    {
                        return Ok(PoolRemovalStatus::PendingTemplateDeletion);
                    }
                }
            }
        }

        // If the Watch cache lags, confirm deletion with at most two direct GETs and no LIST.
        let watch_absence = cache.map(|cache| {
            let pool = cache.is_pool_absent(&pool_name);
            let template = pool.then(|| cache.is_template_absent(&template_name));
            (pool, template)
        });
        if pool_watch_requires_get(watch_absence) {
            return confirm_pool_removal(&self.pools, &self.templates, &pool_name, &template_name)
                .await
                .map_err(api_error);
        }

        Ok(PoolRemovalStatus::Removed)
    }
}
