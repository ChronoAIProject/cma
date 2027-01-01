//! Recover a fenced Create's original controller and prove its Pods are gone.
use crate::{
    allocation_dispatch_policy::allocation_observed_uid_matches,
    allocation_rollback_policy::{
        rollback_bound_runtime_matches, rollback_claim_route, rollback_direct_runtime,
        rollback_finish_native, rollback_live_post_current, rollback_refused_row_current,
        rollback_refused_without_identity, rollback_runtime_claims_controller,
        rollback_within_original_allocation, RollbackAllocationFields, RollbackClaimRoute,
        RollbackDirectRuntime,
    },
    native_allocation_rollback::{
        controller_absence_version, delete_observed_controller, observed_controller_scope,
        refused_pod_absence_version,
    },
};

use super::{
    allocation_dispatch, api_error, lifecycle::delete_parameters, model, rejected,
    AgentSandboxClient,
};
use crate::create_allocation::{
    AllocationResource, AllocationRollbackJournal, CreateAllocation, CreateAllocationFinality,
    CreateAllocationRollback, RecordedAllocationPost,
};
use cma_sandbox_contract::error::Result;

impl AgentSandboxClient {
    // formal: blocked — Combine the original direct and native rollback receipts under one retained authority. | Layer 3 rollback, journal and native cleanup | Preserve the original journal read order, runtime attribution and all pending exits. | allocation_rollback::tests::fenced_create_waits_for_lost_post_and_owned_pods_then_replays_delete
    pub async fn finalize_create_allocation(
        &self,
        rollback: &CreateAllocationRollback,
        journal: &dyn AllocationRollbackJournal,
    ) -> Result<Option<CreateAllocationFinality>> {
        let sandbox = journal
            .fenced_post(rollback, AllocationResource::Sandbox)
            .await?;
        let claim = journal
            .fenced_post(rollback, AllocationResource::Claim)
            .await?;
        let runtime = rollback.original_runtime.as_ref();
        let direct_runtime = match rollback_direct_runtime(
            sandbox.as_ref().map(|record| record.post.name.as_str()),
            claim.is_some(),
            runtime,
        ) {
            RollbackDirectRuntime::CheckName(controller, runtime) => {
                let (name, _) = super::parse_handle(runtime)?;
                rollback_runtime_claims_controller(name, controller).then_some(runtime)
            }
            RollbackDirectRuntime::Direct(runtime) => Some(runtime),
            RollbackDirectRuntime::None => None,
        };
        let direct = if let Some(record) = sandbox {
            let Some(proof) = self
                .finalize_create_controller(rollback, journal, &record, direct_runtime)
                .await?
            else {
                return Ok(None);
            };
            Some(proof)
        } else {
            None
        };
        let (record, target, native_runtime) = match rollback_claim_route(
            claim,
            rollback.native_claim.as_deref(),
            runtime,
            direct_runtime.is_some(),
        ) {
            RollbackClaimRoute::DirectOnly => return Ok(direct),
            RollbackClaimRoute::Pending => return Ok(None),
            RollbackClaimRoute::CheckNative(record, target, native_runtime) => {
                (record, target, native_runtime)
            }
        };
        let home_scope = if target.request.home.policy.is_native_vct() {
            &self.native_home_scope
        } else {
            &self.legacy_home_scope
        };
        let native = self
            .pools
            .finalize_create_claim(
                rollback,
                target,
                journal,
                home_scope,
                record,
                native_runtime,
            )
            .await?;
        let finality = rollback_finish_native(direct, native).map(|(direct, native)| match direct {
            Some(direct) => merge_rollback_finality(direct, native),
            None => native,
        });
        Ok(finality)
    }

    // formal: blocked — Verify original controller custody before deletion and finality. | Kubernetes reads and deletes, durable Layer 3 journal | Observe the original UID, recheck the fence, and prove post-delete controller and Pod absence in the original order. | allocation_rollback::tests::fenced_create_waits_for_lost_post_and_owned_pods_then_replays_delete
    async fn finalize_create_controller(
        &self,
        rollback: &CreateAllocationRollback,
        journal: &dyn AllocationRollbackJournal,
        record: &RecordedAllocationPost,
        bound_runtime: Option<&cma_runtime_wire::runtime::RuntimeHandle>,
    ) -> Result<Option<CreateAllocationFinality>> {
        let post = &record.post;
        if !rollback_within_original_allocation(
            match post.resource {
                AllocationResource::Sandbox => true,
                AllocationResource::Claim => false,
            },
            rollback_allocation_fields(&post.allocation, &post.scope, &post.namespace),
            rollback_allocation_fields(&rollback.allocation, &self.scope, &self.config.namespace),
            model::dns_label(&post.name),
        ) {
            return Err(rejected(
                "Create rollback belongs to another provider allocation",
            ));
        }
        if record.refused {
            return self
                .finalize_refused_create(rollback, journal, record, bound_runtime)
                .await;
        }
        let actual = self
            .sandboxes
            .get_opt(&post.name)
            .await
            .map_err(api_error)?;
        if let Some(actual) = actual {
            let object = allocation_dispatch::observe(post, &actual)?;
            self.owned(&actual)?;
            if !matches_controller(bound_runtime, record, &object.uid)
                || !observed_controller_scope(
                    &actual,
                    &rollback.allocation.sandbox_id,
                    rollback.allocation.runtime_generation,
                )
            {
                return Err(rejected("Create rollback controller identity changed"));
            }
            // The first authenticated readback can settle a lost Create reply.
            // Save its UID before any effects so a lost Delete reply also replays.
            journal.observe_post(post, &object).await?;
            if !self
                .current_fenced_controller(rollback, journal, record, &object.uid)
                .await?
            {
                return Ok(None);
            }
            delete_observed_controller(&self.sandboxes, &post.name, &actual, delete_parameters)
                .await
                .map_err(api_error)?;
            // Observe absence in a fresh call even if the DELETE was acknowledged.
            return Ok(None);
        }
        let Some(controller) = record.object.as_ref() else {
            return Ok(None);
        };
        if !matches_controller(bound_runtime, record, &controller.uid) {
            return Err(rejected(
                "Create rollback controller differs from original runtime",
            ));
        }
        let Some(_) = self.absent_allocation_name(&post.name).await? else {
            return Ok(None);
        };
        let Some(pod_list_version) = self
            .pools
            .member_pod_absence_version(&post.name, &controller.uid)
            .await?
            .filter(|version| version != "0")
        else {
            return Ok(None);
        };
        let Some(controller_list_version) = self.absent_allocation_name(&post.name).await? else {
            return Ok(None);
        };
        if !self
            .current_fenced_controller(rollback, journal, record, &controller.uid)
            .await?
        {
            return Ok(None);
        }
        Ok(Some(CreateAllocationFinality {
            rollback: rollback.clone(),
            controller: Some(controller.clone()),
            claim: None,
            claim_list_version: None,
            claim_compute_inventory: None,
            claim_cleanup: None,
            controller_list_version,
            pod_list_version,
        }))
    }

    // formal: blocked — Finalize only the original refused POST after independent provider absences. | Kubernetes inventory and durable Layer 3 journal | Require no controller identity and confirm the same refused operation after the original controller and Pod checks. | allocation_rollback::tests::definitive_create_refusal_settles_without_deleting_an_allocation
    async fn finalize_refused_create(
        &self,
        rollback: &CreateAllocationRollback,
        journal: &dyn AllocationRollbackJournal,
        record: &RecordedAllocationPost,
        bound_runtime: Option<&cma_runtime_wire::runtime::RuntimeHandle>,
    ) -> Result<Option<CreateAllocationFinality>> {
        if !rollback_refused_without_identity(record.object.is_some(), bound_runtime.is_some()) {
            return Err(rejected("refused Create has an allocation identity"));
        }
        let name = &record.post.name;
        if self.absent_allocation_name(name).await?.is_none() {
            return Ok(None);
        }
        let Some(pod_list_version) =
            refused_pod_absence_version(&self.pods, name, &self.config.namespace)
                .await
                .map_err(api_error)?
        else {
            return Ok(None);
        };
        let Some(controller_list_version) = self.absent_allocation_name(name).await? else {
            return Ok(None);
        };
        let current = journal
            .fenced_post(rollback, AllocationResource::Sandbox)
            .await?;
        if !rollback_refused_row_current(current.as_ref().map(|row| row == record)) {
            return Ok(None);
        }
        Ok(Some(CreateAllocationFinality {
            rollback: rollback.clone(),
            controller: None,
            claim: None,
            claim_list_version: None,
            claim_compute_inventory: None,
            claim_cleanup: None,
            controller_list_version,
            pod_list_version,
        }))
    }

    // formal: blocked — Read the current journal fence and require the original POST and recorded UID. | Durable Layer 3 journal and persisted allocation record | Keep an absent or superseded record different from the exact retained controller. | allocation_rollback::tests::fenced_create_waits_for_lost_post_and_owned_pods_then_replays_delete
    async fn current_fenced_controller(
        &self,
        rollback: &CreateAllocationRollback,
        journal: &dyn AllocationRollbackJournal,
        original: &RecordedAllocationPost,
        uid: &str,
    ) -> Result<bool> {
        let current = journal
            .fenced_post(rollback, AllocationResource::Sandbox)
            .await?;
        Ok(rollback_live_post_current(
            current.as_ref().map(|next| next.post == original.post),
            current
                .as_ref()
                .and_then(|next| next.object.as_ref())
                .map(|object| object.uid.as_str()),
            uid,
        ))
    }

    // formal: blocked — Read the exact original controller’s presence. | Kube named read | Preserve provider errors and the fixed absent-GET observation. | allocation_rollback::tests::definitive_create_refusal_settles_without_deleting_an_allocation
    async fn absent_allocation_name(&self, name: &str) -> Result<Option<String>> {
        controller_absence_version(&self.sandboxes, name)
            .await
            .map_err(api_error)
    }
}

// formal: no decision — Preserve the direct controller evidence and copy the native Claim, inventory and cleanup evidence into its corresponding fields.
fn merge_rollback_finality(
    mut direct: CreateAllocationFinality,
    native: CreateAllocationFinality,
) -> CreateAllocationFinality {
    direct.claim = native.claim;
    direct.claim_list_version = native.claim_list_version;
    direct.claim_compute_inventory = Some((native.controller_list_version, native.pod_list_version));
    direct.claim_cleanup = native.claim_cleanup;
    direct
}

// formal: no decision — Borrow each original allocation and provider scope field without comparison.
fn rollback_allocation_fields<'a>(
    allocation: &'a CreateAllocation,
    scope: &'a crate::HomeVolumeScope,
    namespace: &'a str,
) -> RollbackAllocationFields<'a> {
    RollbackAllocationFields {
        scope: scope.as_str(),
        namespace,
        sandbox_id: &allocation.sandbox_id,
        allocation_id: &allocation.allocation_id,
        operation_id: &allocation.operation_id,
        originating_fence: allocation.originating_fence,
        runtime_generation: allocation.runtime_generation,
    }
}

// formal: blocked — Match the original recorded controller and optional bound runtime. | Layer 3 runtime handle parser | Reject an unparseable bound runtime and apply exact name and UID rules to its parsed fields. | allocation_rollback::tests::fenced_create_waits_for_lost_post_and_owned_pods_then_replays_delete
fn matches_controller(
    bound_runtime: Option<&cma_runtime_wire::runtime::RuntimeHandle>,
    record: &RecordedAllocationPost,
    uid: &str,
) -> bool {
    allocation_observed_uid_matches(
        record.object.as_ref().map(|object| object.uid.as_str()),
        uid,
    ) && bound_runtime.is_none_or(|handle| {
        super::parse_handle(handle).is_ok_and(|(name, expected_uid)| {
            rollback_bound_runtime_matches(name, expected_uid, &record.post.name, uid)
        })
    })
}

#[cfg(test)]
#[path = "allocation_rollback_tests.rs"]
pub(super) mod tests;
