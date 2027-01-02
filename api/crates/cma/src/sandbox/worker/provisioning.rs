//! Rollback observations for an admitted Sandbox create.

use std::sync::Arc;

use cma_core_store::create_rollback::detached_checkpoint::{
    cold_checkpoint_matches, detached_capture_matches, detached_checkpoint_matches,
};

use cma_operation_runner::fenced_timeout::provision_sandbox::{
    fence_provision_allocation, ProvisionRollbackFinality, ProvisionRollbackPort,
};
use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
    provision_checkpoint_member, provision_home_capture, provision_home_readback,
    provision_rollback_home, ProvisionHomeCaptureAction, ProvisionHomeCaptureObservation,
    ProvisionHomeMode, ProvisionHomeRequest, ProvisionRollbackHome,
};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use layer3_adapter::create_allocation::{
    AllocationResource, AllocationRollbackJournal, CreateAllocationClaim, CreateAllocationRollback,
};

#[path = "provisioning_prepared.rs"]
mod prepared;

use super::fenced_timeout::{
    constructed, ExecError, OperationContext, QuiescenceAuthority, QuiescenceEvidence,
    QuiescenceProof,
};
use super::native_create::{CreateRollbackReceipt, RollbackHome};
use super::SandboxWorker;
use crate::store::{
    warm_pools_v2::adapter_contract::DetachedHomeAuthority, MongoSandboxStore, V2ClaimGuardRollback,
};

enum ProvisionCheckpoint {
    Detached(Box<DetachedProviderCheckpoint>),
    Journal(Option<NativePoolCleanup>),
}

struct DetachedProviderCheckpoint {
    revision: u64,
    authority: DetachedHomeAuthority,
    cleanup: NativePoolCleanup,
}

struct ProvisionRollbackEffects<'a> {
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
}

impl ProvisionRollbackPort for ProvisionRollbackEffects<'_> {
    type Detached = (Sandbox, DetachedHomeAuthority, Option<NativePoolCleanup>);
    type Guard = V2ClaimGuardRollback;
    type Checkpoint = ProvisionCheckpoint;
    type Error = ExecError;

    async fn journaled(&self) -> Result<bool, ExecError> {
        Ok(self.store.has_journaled_cold_allocation(self.ctx).await?)
    }

    async fn detached(&self) -> Result<Option<Self::Detached>, ExecError> {
        Ok(self
            .store
            .read_detached_v2_create_rollback(self.ctx)
            .await?)
    }

    async fn guard(&self) -> Result<Option<Self::Guard>, ExecError> {
        Ok(self
            .store
            .read_v2_claim_guard_for_rollback(self.ctx)
            .await?)
    }

    async fn confirm_local(&self) -> Result<bool, ExecError> {
        Ok(self
            .store
            .confirm_undispatched_create_rollback(self.ctx)
            .await?)
    }

    fn placement_current(&self) -> bool {
        super::require_sandbox_provider_placement(self.ctx).is_ok()
    }

    async fn confirm_unsent(&self) -> Result<bool, ExecError> {
        Ok(self.store.confirm_unsent_journaled_create(self.ctx).await?)
    }

    // formal: blocked — Fence the detached allocation and keep the original record with the exact provider checkpoint. | async provider and Store | The post-provider detached readback proves custody before returning the checkpoint. | sandbox::worker_tests::home_tests::preflight_takeover::detached::detached_home_rollback_recovers_an_absent_member_after_takeover
    async fn fence_detached(
        &self,
        (parent, detached, _): Self::Detached,
    ) -> Result<Option<Self::Checkpoint>, ExecError> {
        let checkpoint = self
            .worker
            .fence_detached_v2_create(self.store, self.ctx, &parent, &detached)
            .await?;
        Ok(checkpoint.map(|cleanup| {
            ProvisionCheckpoint::Detached(Box::new(DetachedProviderCheckpoint {
                revision: parent.revision,
                authority: detached,
                cleanup,
            }))
        }))
    }

    async fn fence_guard(&self, guard: Self::Guard) -> Result<bool, ExecError> {
        Ok(self
            .store
            .fence_v2_claim_guard_rollback(self.ctx, &guard)
            .await?)
    }

    // formal: blocked — Read the fenced parent, ask the provider, and carry its matched checkpoint. | async Store and provider | CreateAllocationFinality::matches binds the original rollback, including when it has no Claim. | sandbox::worker_tests::execution_tests::b2_mongo_contracts::cold_faults::cold_home_reply_loss_recovers_the_original_scoped_allocation
    async fn fence_provider(&self) -> Result<Option<Self::Checkpoint>, ExecError> {
        let Some((parent, _)) = self.store.read_rollback_create(self.ctx).await? else {
            return Ok(None);
        };
        let (rollback, journal) = provider_rollback(self.store, self.ctx, &parent)?;
        let finality = self
            .worker
            .dependencies
            .adapter
            .finalize_create_allocation(&rollback, journal.as_ref())
            .await
            .map_err(|_| {
                SandboxStoreError::Unavailable("Create provider finality is unavailable".into())
            })?;
        Ok(finality
            .filter(|proof| proof.matches(&rollback))
            .map(|proof| ProvisionCheckpoint::Journal(proof.claim_cleanup().cloned())))
    }
}

impl SandboxWorker {
    /// Fence the allocation, then carry its original provider evidence into capture.
    // formal: blocked — Run the fenced rollback and capture under its exact positive evidence. | async Store and provider | Early refusal skips capture, which uses the original proof and provider checkpoint. | sandbox::worker_tests::home_tests::preflight_takeover::detached::detached_home_rollback_recovers_an_absent_member_after_takeover
    pub(crate) async fn fence_and_capture_create_rollback(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
    ) -> Result<Option<(QuiescenceProof, CreateRollbackReceipt)>, ExecError> {
        let Some((proof, checkpoint)) = self.fence_create_allocation_observed(store, ctx).await?
        else {
            return Ok(None);
        };
        self.capture_rollback(store, ctx, proof, None, checkpoint)
            .await
    }

    #[cfg(test)]
    pub(in crate::sandbox) async fn fence_and_capture_after_test_read(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        after_fence: impl std::future::Future<Output = ()>,
    ) -> Result<Option<(QuiescenceProof, CreateRollbackReceipt)>, ExecError> {
        let Some((proof, checkpoint)) = self.fence_create_allocation_observed(store, ctx).await?
        else {
            return Ok(None);
        };
        after_fence.await;
        self.capture_rollback(store, ctx, proof, None, checkpoint)
            .await
    }

    #[cfg(test)]
    // formal: blocked — Return the fencing proof to callers that drive capture separately. | async Store and provider | The fixture observes the exact allocation proof. | sandbox::worker_tests::home_tests::preflight_takeover::detached::detached_home_rollback_recovers_an_absent_member_after_takeover
    pub(crate) async fn fence_create_allocation(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
    ) -> Result<Option<QuiescenceProof>, ExecError> {
        Ok(self
            .fence_create_allocation_observed(store, ctx)
            .await?
            .map(|(proof, _)| proof))
    }

    // formal: blocked — Qualify the fenced allocation before constructing its rollback proof. | async MongoDB and provider | The Provision runner carries the original provider record; QuiescenceProof::confirm binds the original context and target. | sandbox::worker_tests::home_tests::preflight_takeover::detached::detached_home_rollback_recovers_an_absent_member_after_takeover
    async fn fence_create_allocation_observed(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
    ) -> Result<Option<(QuiescenceProof, Option<ProvisionCheckpoint>)>, ExecError> {
        let finality = if self.config.provision_engine_enabled {
            let effects = ProvisionRollbackEffects {
                worker: self,
                store,
                ctx,
            };
            constructed(|| fence_provision_allocation(&effects, ctx.lease.op_kind)).await?
        } else {
            self.fence_legacy_create(store, ctx)
                .await?
                .then_some(ProvisionRollbackFinality::Local)
        };
        let Some(finality) = finality else {
            return Ok(None);
        };
        let checkpoint = match finality {
            ProvisionRollbackFinality::Local => None,
            ProvisionRollbackFinality::Provider(checkpoint) => Some(checkpoint),
        };
        let evidence = QuiescenceEvidence::Allocation {
            authority: QuiescenceAuthority {
                action_key: ctx.quiescence_key().to_string(),
                runtime_generation: ctx.runtime_generation,
                owner_member: ctx.lease.owner_member.clone(),
                owner_epoch: ctx.owner_epoch,
            },
            target: ctx.quiescence_target.clone(),
            late_requests_fenced: true,
            inventory_complete: true,
            surviving_pods: 0,
        };
        QuiescenceProof::confirm(ctx, evidence)
            .map(|proof| Some((proof, checkpoint)))
            .ok_or(ExecError::MismatchedProof)
    }

    async fn fence_legacy_create(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
    ) -> Result<bool, ExecError> {
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox {
            return Ok(false);
        }
        if store.has_journaled_cold_allocation(ctx).await?
            || store.read_detached_v2_create_rollback(ctx).await?.is_some()
            || store.read_v2_claim_guard_for_rollback(ctx).await?.is_some()
        {
            if !self.fence_dispatched_create(store, ctx).await? {
                return Ok(false);
            }
        } else if !store.confirm_undispatched_create_rollback(ctx).await? {
            // Prepared or dispatched compute requires positive provider
            // finality. An inventory miss cannot exclude an in-flight create.
            return Ok(false);
        }
        Ok(true)
    }

    async fn fence_dispatched_create(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
    ) -> Result<bool, ExecError> {
        if super::require_sandbox_provider_placement(ctx).is_err() {
            return Ok(false);
        }
        if store.confirm_unsent_journaled_create(ctx).await? {
            return Ok(true);
        }
        if let Some((parent, detached, _)) = store.read_detached_v2_create_rollback(ctx).await? {
            return self
                .fence_detached_v2_create(store, ctx, &parent, &detached)
                .await
                .map(|checkpoint| checkpoint.is_some());
        }
        if let Some(guard_rollback) = store.read_v2_claim_guard_for_rollback(ctx).await? {
            return Ok(store
                .fence_v2_claim_guard_rollback(ctx, &guard_rollback)
                .await?
                && super::require_sandbox_provider_placement(ctx).is_ok());
        }
        let Some((parent, _)) = store.read_rollback_create(ctx).await? else {
            return Ok(false);
        };
        let (rollback, journal) = provider_rollback(store, ctx, &parent)?;
        let finality = self
            .dependencies
            .adapter
            .finalize_create_allocation(&rollback, journal.as_ref())
            .await
            .map_err(|_| {
                SandboxStoreError::Unavailable("Create provider finality is unavailable".into())
            })?;
        Ok(finality.is_some_and(|proof| proof.matches(&rollback))
            && super::require_sandbox_provider_placement(ctx).is_ok())
    }

    // formal: blocked — Fence the original detached Claim, recheck placement, and join its exact stored and returned records. | async Store and provider | detached_checkpoint_matches compares the whole post-provider read, including the bound member. | sandbox::worker_tests::home_tests::preflight_takeover::detached::detached_home_rollback_recovers_an_absent_member_after_takeover
    async fn fence_detached_v2_create(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        parent: &layer2_core::sandbox::Sandbox,
        detached: &crate::store::warm_pools_v2::adapter_contract::DetachedHomeAuthority,
    ) -> Result<Option<NativePoolCleanup>, ExecError> {
        let Some(origin) = detached.home_receipt.native_authority.as_deref() else {
            return Ok(None);
        };
        let claim = &origin.claim;
        let member = layer3_adapter::agent_sandbox::NativePoolMember::new(
            detached.sandbox_name.clone(),
            detached.sandbox_uid.clone(),
            Some(detached.pvc_uid.clone()),
        );
        let rollback = CreateAllocationRollback {
            allocation: layer3_adapter::create_allocation::CreateAllocation {
                sandbox_id: ctx.sandbox_id.to_string(),
                allocation_id: layer2_core::DeterministicKeyTree::runtime_allocation_name(
                    parent.id.as_str(),
                ),
                operation_id: ctx.lease.op_id.clone(),
                originating_fence: ctx.lease.originating_fence(),
                runtime_generation: ctx.runtime_generation,
            },
            owner_member: ctx.lease.owner_member.clone(),
            owner_epoch: ctx.owner_epoch,
            write_fence: ctx.lease.op_fence,
            action_key: ctx.quiescence_key().to_string(),
            original_runtime: Some(layer3_adapter::RuntimeHandle(format!(
                "agent-sandbox:{}:{}",
                detached.sandbox_name, detached.sandbox_uid
            ))),
            native_claim: Some(Box::new(CreateAllocationClaim {
                request: claim.request.clone(),
                recorded: Some(claim.clone()),
            })),
        };
        let unavailable =
            |_| SandboxStoreError::Unavailable("Create provider finality is unavailable".into());
        let Some(pools) = self
            .dependencies
            .adapter
            .native_pools_for_home(&detached.home_attachment.request)
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let journal = prepared::PreparedCleanupJournal {
            store: store.clone(),
            ctx: ctx.clone(),
            rollback: rollback.clone(),
        };
        let finality = pools
            .finalize_prepared_claim(&rollback, &member, &journal)
            .await
            .map_err(unavailable)?;
        let Some(confirmed) = finality
            .filter(|proof| proof.matches(&rollback))
            .and_then(|proof| proof.claim_cleanup().cloned())
        else {
            return Ok(None);
        };
        if super::require_sandbox_provider_placement(ctx).is_err() {
            return Ok(None);
        }
        let Some((current, held, checkpoint)) = store.read_detached_v2_create_rollback(ctx).await?
        else {
            return Ok(None);
        };
        if self.config.provision_engine_enabled {
            return Ok(detached_checkpoint_matches(
                parent.revision,
                detached,
                &confirmed,
                Some((current.revision, &held, checkpoint.as_ref())),
            )
            .then_some(confirmed));
        }
        if current.revision != parent.revision
            || held != *detached
            || checkpoint.as_ref() != Some(&confirmed)
        {
            return Ok(None);
        }
        Ok(provision_checkpoint_member(
            (member.name.as_str(), member.uid.as_str()),
            &confirmed.members,
        )
        .then_some(confirmed))
    }

    /// Qualify the storage allocation after the provider has fenced compute.
    /// A lost home-prepare reply is recoverable from the original storage scope.
    #[cfg(test)]
    // formal: blocked — Run the rollback capture phase for fixtures that already hold a fencing proof. | async Store and provider | The split fixture drives the original request and all inventory outcomes. | sandbox::worker_tests::home_tests::preflight_takeover::rollback_inventory::cold_home_rollback_inventory_keeps_the_exact_original_row
    pub(crate) async fn capture_create_rollback(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        proof: QuiescenceProof,
    ) -> Result<Option<(QuiescenceProof, CreateRollbackReceipt)>, ExecError> {
        self.capture_rollback(store, ctx, proof, None, None).await
    }

    /// A prepared rollback carries exactly the checkpoint its provider proved.
    pub(crate) async fn capture_prepared_rollback(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        confirmed: NativePoolCleanup,
    ) -> Result<Option<(QuiescenceProof, CreateRollbackReceipt)>, ExecError> {
        self.capture_rollback(store, ctx, proof, Some(confirmed), None)
            .await
    }

    // formal: blocked — Reread fenced rollback data and keep the matching provider and Store evidence. | async Store and provider | The exact detached and journal checkpoint rules compare both original observations before constructing the receipt. | sandbox::worker_tests::home_tests::preflight_takeover::detached::detached_home_rollback_recovers_an_absent_member_after_takeover
    async fn capture_rollback(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        confirmed: Option<NativePoolCleanup>,
        provider: Option<ProvisionCheckpoint>,
    ) -> Result<Option<(QuiescenceProof, CreateRollbackReceipt)>, ExecError> {
        if !proof.matches(ctx) {
            return Err(ExecError::MismatchedProof);
        }
        let Some((parent, home_dispatched)) = store.read_rollback_create(ctx).await? else {
            return Ok(None);
        };
        let detached_v2 = if ctx.lease.op_kind == MajorOpKind::ProvisionSandbox {
            store.read_detached_v2_create_rollback(ctx).await?
        } else {
            None
        };
        let (detached_home, detached_cleanup) = match detached_v2 {
            Some((detached_parent, detached, Some(confirmed))) => {
                let matches = if self.config.provision_engine_enabled {
                    detached_capture_matches(
                        parent.revision,
                        detached_parent.revision,
                        &detached,
                        &confirmed,
                    )
                } else {
                    detached_parent.revision == parent.revision
                        && detached
                            .home_receipt
                            .native_authority
                            .as_deref()
                            .is_some_and(|origin| {
                                confirmed.claim.as_ref() == Some(&origin.claim)
                                    && provision_checkpoint_member(
                                        (
                                            detached.sandbox_name.as_str(),
                                            origin.sandbox_uid.as_str(),
                                        ),
                                        &confirmed.members,
                                    )
                            })
                };
                if !matches {
                    return Ok(None);
                }
                match &provider {
                    Some(ProvisionCheckpoint::Detached(proved)) => {
                        if !detached_checkpoint_matches(
                            proved.revision,
                            &proved.authority,
                            &proved.cleanup,
                            Some((detached_parent.revision, &detached, Some(&confirmed))),
                        ) {
                            return Ok(None);
                        }
                    }
                    Some(ProvisionCheckpoint::Journal(_)) => return Ok(None),
                    None => {}
                }
                (Some(detached), Some(confirmed))
            }
            Some(_) => return Ok(None),
            None if matches!(&provider, Some(ProvisionCheckpoint::Detached(_))) => return Ok(None),
            None => (None, None),
        };
        let original_request = provision_rollback_home(
            detached_home.is_some(),
            home_dispatched,
            parent
                .lifecycle
                .home
                .as_deref()
                .map(|home| ProvisionRollbackHome {
                    request: &home.request,
                    released: home.released,
                    native_claim: home.native_pool.is_some(),
                    receipt: home.receipt.is_some(),
                }),
        );
        let observed_home = match original_request {
            Some(request) => {
                let Some(home) = self
                    .read_dispatched_rollback_home(store, ctx, request)
                    .await?
                else {
                    return Ok(None);
                };
                Some(home)
            }
            None => None,
        };
        let claim_cleanup = if let Some(confirmed) = detached_cleanup {
            Some(confirmed)
        } else if ctx.lease.op_kind == MajorOpKind::ProvisionSandbox
            && parent
                .lifecycle
                .home
                .as_ref()
                .is_some_and(|home| home.native_pool.is_some())
            && store.has_journaled_cold_allocation(ctx).await?
        {
            let (rollback, journal) = provider_rollback(store, ctx, &parent)?;
            journal
                .fenced_post(&rollback, AllocationResource::Claim)
                .await
                .map_err(|_| {
                    SandboxStoreError::Unavailable(
                        "Create Claim cleanup journal is unavailable".into(),
                    )
                })?
                .and_then(|record| record.claim_cleanup)
        } else if ctx.lease.op_kind == MajorOpKind::ClaimPreparedSandbox {
            // Exactly the checkpoint the provider proved; the terminal
            // requalifies the same value in its transaction.
            let confirmed = confirmed.ok_or(SandboxStoreError::Conflict)?;
            let recorded = store.prepared_claim_cleanup(ctx).await?.flatten();
            let exact = if self.prepared_create_engine_enabled() {
                recorded.as_ref().is_some_and(|recorded| {
                    layer3_adapter::agent_sandbox::retained_native_cleanup_matches(&confirmed, recorded)
                })
            } else {
                recorded.as_ref() == Some(&confirmed)
            };
            if !exact {
                return Ok(None);
            }
            Some(confirmed)
        } else {
            None
        };
        if let Some(ProvisionCheckpoint::Journal(proved)) = &provider {
            if !cold_checkpoint_matches(proved.as_ref(), claim_cleanup.as_ref()) {
                return Ok(None);
            }
        }
        let startup = if ctx.lease.op_kind == MajorOpKind::ClaimPreparedSandbox {
            Some(store.read_rollback_startup(&parent).await?)
        } else {
            None
        };
        Ok(Some((
            proof,
            CreateRollbackReceipt {
                parent,
                startup,
                observed_home,
                detached_home,
                claim_cleanup,
            },
        )))
    }

    // formal: blocked — Read the original dispatched Home inventory and retain its receipt or an outstanding obligation. | provider and MongoDB effects | provision_home_capture authorizes each read in order and retains typed errors. provision_home_readback selects the unique exact request before receipt validation. | sandbox::worker_tests::home_tests::preflight_takeover::rollback_inventory::cold_home_rollback_inventory_keeps_the_exact_original_row
    async fn read_dispatched_rollback_home(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        request: &layer3_adapter::HomeVolumeRequest,
    ) -> Result<Option<RollbackHome>, ExecError> {
        use ProvisionHomeCaptureAction as Action;
        use ProvisionHomeCaptureObservation as Observation;

        let mut observed = Observation::Storage(self.dependencies.adapter.home_volumes());
        loop {
            observed = match provision_home_capture(observed) {
                Action::CheckScope(storage) => Observation::Scope(
                    storage,
                    request
                        .scope
                        .as_ref()
                        .is_some_and(|scope| storage.accepts_scope(scope)),
                ),
                Action::ReadInventory(storage) => Observation::Inventory(
                    storage
                        .inventory()
                        .await
                        .map(|inventory| {
                            let rows: Vec<_> = inventory
                                .iter()
                                .map(|attachment| home_readback_request(&attachment.request))
                                .collect();
                            let selected =
                                provision_home_readback(home_readback_request(request), &rows);
                            (selected, inventory)
                        })
                        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()).into()),
                ),
                Action::Validate(index, inventory) => Observation::Receipt(
                    inventory
                        .into_iter()
                        .nth(index)
                        .ok_or_else(|| {
                            SandboxStoreError::Corrupt("Home inventory index is missing".into())
                        })
                        .and_then(|attachment| {
                            attachment
                                .receipt
                                .validate_for(request)
                                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                            Ok(attachment.receipt)
                        })
                        .map_err(Into::into),
                ),
                Action::ConfirmExpiry => Observation::Expired(
                    store
                        .expired_unbound_home(ctx, request)
                        .await
                        .map_err(Into::into),
                ),
                Action::Pending => return Ok(None),
                Action::Outstanding => return Ok(Some(RollbackHome::Outstanding)),
                Action::Observed(receipt) => {
                    return Ok(Some(RollbackHome::Observed(Box::new(receipt))));
                }
                Action::MissingStorage => {
                    return Err(SandboxStoreError::Unavailable(
                        "original home authority is unavailable".into(),
                    )
                    .into());
                }
                Action::Conflict => return Err(SandboxStoreError::Conflict.into()),
                Action::Refuse(error) => return Err(error),
            };
        }
    }
}

// formal: blocked — Project the retained Home request and each persisted policy tag. | Layer 3 Home request | The literal projection fixture checks every field and layout used by provision_home_readback. | sandbox::worker::provisioning::provision_home_request_preserves_every_layout_and_field
fn home_readback_request(request: &layer3_adapter::HomeVolumeRequest) -> ProvisionHomeRequest<'_> {
    let layer3_adapter::HomeVolumeRequest {
        sandbox_id,
        volume_id,
        policy,
        scope,
    } = request;
    let layer3_adapter::HomeVolumePolicy {
        mode,
        storage_class,
        capacity_gib,
        template_name,
        template_generation,
    } = policy;
    ProvisionHomeRequest {
        sandbox: sandbox_id,
        volume: volume_id,
        mode: match mode {
            layer3_adapter::HomeVolumeMode::LegacySnapshot => ProvisionHomeMode::LegacySnapshot,
            layer3_adapter::HomeVolumeMode::NativeVctEmptyV1 => ProvisionHomeMode::NativeVctEmptyV1,
            layer3_adapter::HomeVolumeMode::NativeVctFullHomeV2 => {
                ProvisionHomeMode::NativeVctFullHomeV2
            }
        },
        storage_class,
        capacity_gib: *capacity_gib,
        template_name,
        template_generation,
        scope: scope.as_ref().map(layer3_adapter::HomeVolumeScope::as_str),
    }
}

#[cfg(test)]
#[test]
fn provision_home_request_preserves_every_layout_and_field() {
    use layer3_adapter::{HomeVolumeMode, HomeVolumePolicy, HomeVolumeRequest, HomeVolumeScope};

    let scope = HomeVolumeScope::from_authority("fixture", &["scope"]).unwrap();
    for (mode, expected) in [
        (
            HomeVolumeMode::LegacySnapshot,
            ProvisionHomeMode::LegacySnapshot,
        ),
        (
            HomeVolumeMode::NativeVctEmptyV1,
            ProvisionHomeMode::NativeVctEmptyV1,
        ),
        (
            HomeVolumeMode::NativeVctFullHomeV2,
            ProvisionHomeMode::NativeVctFullHomeV2,
        ),
    ] {
        let request = HomeVolumeRequest {
            sandbox_id: "original-sandbox".into(),
            volume_id: "original-volume".into(),
            policy: HomeVolumePolicy {
                mode,
                storage_class: "fixture-class".into(),
                capacity_gib: 16,
                template_name: "original-template".into(),
                template_generation: "original-generation".into(),
            },
            scope: Some(scope.clone()),
        };
        let actual = home_readback_request(&request);
        assert_eq!(actual.sandbox, "original-sandbox");
        assert_eq!(actual.volume, "original-volume");
        assert!(actual.mode == expected);
        assert_eq!(actual.storage_class, "fixture-class");
        assert_eq!(actual.capacity_gib, 16);
        assert_eq!(actual.template_name, "original-template");
        assert_eq!(actual.template_generation, "original-generation");
        assert_eq!(actual.scope, Some(scope.as_str()));
        assert_eq!(
            home_readback_request(&HomeVolumeRequest {
                scope: None,
                ..request
            })
            .scope,
            None
        );
    }
}

fn provider_rollback(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    parent: &layer2_core::sandbox::Sandbox,
) -> Result<(CreateAllocationRollback, Arc<dyn AllocationRollbackJournal>), SandboxStoreError> {
    let (allocation, journal) = store
        .create_allocation_journal(ctx)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let rollback = CreateAllocationRollback {
        allocation,
        owner_member: ctx.lease.owner_member.clone(),
        owner_epoch: ctx.owner_epoch,
        write_fence: ctx.lease.op_fence,
        action_key: ctx.quiescence_key().to_string(),
        original_runtime: parent
            .runtime
            .as_ref()
            .map(|runtime| layer3_adapter::RuntimeHandle(runtime.runtime_id.clone())),
        native_claim: parent.lifecycle.home.as_ref().and_then(|home| {
            if let Some(native) = &home.native_pool {
                Some(Box::new(CreateAllocationClaim {
                    request: native.request.clone(),
                    recorded: native.claim.clone(),
                }))
            } else {
                home.retained_native_claim().map(|claim| {
                    Box::new(CreateAllocationClaim {
                        request: claim.request.clone(),
                        recorded: Some(claim.clone()),
                    })
                })
            }
        }),
    };
    Ok((rollback, journal))
}

#[cfg(test)]
use super::support::{adapter_failure, dependency_failure, runtime};
#[cfg(test)]
use layer2_core::{
    rfc3339_at,
    sandbox::{lifecycle::OpExecPhase, SandboxStatus},
    SandboxId,
};
#[cfg(test)]
use std::time::{Duration, SystemTime};

#[cfg(test)]
impl SandboxWorker {
    pub(in crate::sandbox) async fn create_fixture_profile_workspace(
        &self,
        id: &SandboxId,
        index: u16,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let sandbox = self
            .dependencies
            .store
            .claim_sandbox_work(
                id,
                &self.config.holder,
                rfc3339_at(now),
                rfc3339_at(now + Duration::from_secs(60)),
            )
            .await?
            .ok_or(SandboxStoreError::Conflict)?;
        let Some(runtime) = runtime(&sandbox) else {
            return Err(SandboxStoreError::Corrupt(
                "incomplete profile Workspace claim".into(),
            ));
        };
        let Some(profile) = sandbox
            .profile
            .content
            .workspace_profiles
            .get(usize::from(index))
        else {
            return Err(SandboxStoreError::Corrupt(
                "incomplete profile Workspace claim".into(),
            ));
        };
        let lease = sandbox
            .operation_lease()
            .filter(|lease| {
                sandbox.status == SandboxStatus::Provisioning
                    && lease.op_kind == MajorOpKind::ProvisionSandbox
                    && lease.phase == OpExecPhase::Executing
                    && lease.owner_member == self.config.holder
            })
            .ok_or(SandboxStoreError::Conflict)?;
        let operation_id = lease
            .effect_keys(sandbox.id.as_str())
            .supervisor_operation_key(&format!("create-profile-workspace-{index}"));
        if self.dependencies.workspaces.requires_runtime_adoption() {
            if let Err(error) = crate::sandbox::runtime_attachment::adopt_bound_runtime(
                self.dependencies.adapter.as_ref(),
                &sandbox,
                &self.config.deployment_id,
            )
            .await
            {
                return self
                    .handle_failure(sandbox, adapter_failure(error), now)
                    .await;
            }
        }
        if let Err(error) = self
            .dependencies
            .workspaces
            .create_profile_workspace(&sandbox, &runtime, profile, index, operation_id.as_str())
            .await
        {
            if matches!(
                sandbox.origin,
                layer2_core::sandbox::SandboxOrigin::Lifecycle { .. }
            ) && self
                .dependencies
                .store
                .get_sandbox(&sandbox.id)
                .await?
                .is_some_and(|current| {
                    current.owner == sandbox.owner
                        && current.origin == sandbox.origin
                        && matches!(
                            current.status,
                            SandboxStatus::Retiring | SandboxStatus::Retired
                        )
                })
            {
                // Workspace failure can atomically advance this same parent to retirement.
                return Ok(());
            }
            return self
                .handle_failure(sandbox, dependency_failure(error), now)
                .await;
        }
        Ok(())
    }
}
