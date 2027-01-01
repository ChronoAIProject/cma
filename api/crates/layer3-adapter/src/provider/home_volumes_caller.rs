use cma_sandbox_adapter::{
    home_creation_policy::home_recovered_claim_allowed,
    home_export_job_shape::export_shapes_match,
    home_inventory::{HomeInventory, HomeInventoryError},
    home_volume_identity::project_home_claim_mode,
    home_volume_store_policy::{
        home_allocation_observation, home_provider_rejection_status, home_scope_decision,
        HomeAllocationObservation, HomeScopeDecision,
    },
    home_volumes::{HomeTemplateError, HomeVolumeReleaseError, PersistentHomeProvider},
};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::api::Api;

use crate::{
    AdapterError, HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest,
    HomeVolumeScope, HomeVolumeStore, Result,
};

#[path = "home_volume_identity_caller.rs"]
mod identity;

#[path = "home_original_claim_caller.rs"]
mod original_claim;

#[path = "home_finality_caller.rs"]
mod finality_receipts;

#[path = "home_snapshots_caller.rs"]
mod snapshots;

#[path = "home_snapshot_job_authority_fields.rs"]
mod export_authority_fields;
use export_authority_fields::{home_attachment_fields, home_receipt_fields};
#[path = "home_snapshot_views_caller.rs"]
mod snapshot_views;

#[path = "home_snapshot_jobs_caller.rs"]
mod snapshot_jobs;

/// Namespaced disk allocation and cleanup beneath recorded Sandbox home authority.
#[derive(Clone)]
pub struct PersistentHomeVolumes {
    provider: PersistentHomeProvider,
}

impl PersistentHomeVolumes {
    // formal: blocked — Validate the typed request, then translate the provider inventory result. | Kubernetes inventory and typed Home validation | The Adapter recovery uses native_home_recovery_page on the original cursor and checks every observed claim with the supplied validator. | agent_sandbox::pool::recovery_tests::lost_attachment_recovers_original_disk_after_claim_and_seed_disappear
    pub(crate) async fn recover_native_claim(
        claims: &Api<PersistentVolumeClaim>,
        namespace: &str,
        controller: &str,
        request: &HomeVolumeRequest,
    ) -> Result<Option<PersistentVolumeClaim>> {
        use cma_sandbox_adapter::home_native_recovery::{
            recover_native_claim, NativeHomeRecoveryError,
        };

        request.validate()?;
        recover_native_claim(claims, controller, &request.computed_sha256(), |claim| {
            identity::validate_claim(namespace, controller, request, claim).map(|_| ())
        })
        .await
        .map_err(|error| match error {
            NativeHomeRecoveryError::List(error) => failure("recover native durable home", error),
            NativeHomeRecoveryError::Claim(error) => error,
            NativeHomeRecoveryError::Rejected(detail) => AdapterError::Rejected(detail.into()),
            NativeHomeRecoveryError::Unavailable(detail) => {
                AdapterError::Unavailable(detail.into())
            }
        })
    }

    // formal: blocked — Route the actual Home mode and authority. | Runtime Wire validation and Sandbox Adapter home_scope_decision | Refuse native modes before checking recorded scope, preserving historic local scope. | provider::home_volumes::tests::foreign_allocation_scope_is_rejected_before_any_kubernetes_request
    fn validate_request_scope(&self, request: &HomeVolumeRequest) -> Result<()> {
        request.validate()?;
        match home_scope_decision(
            project_home_claim_mode(request.policy.mode),
            request.scope.as_ref().map(HomeVolumeScope::as_str),
            self.provider.scope().as_str(),
        ) {
            HomeScopeDecision::Direct => Ok(()),
            HomeScopeDecision::Native => Err(AdapterError::Rejected(
                "controller-owned homes cannot use direct PVC effects".into(),
            )),
            HomeScopeDecision::Foreign => Err(AdapterError::Rejected(
                "home allocation belongs to another Kubernetes authority".into(),
            )),
        }
    }
    pub(crate) fn validate_pool_storage(
        namespace: &str,
        controller: &str,
        request: &HomeVolumeRequest,
        claim: &PersistentVolumeClaim,
    ) -> Result<()> {
        identity::validate_storage(namespace, controller, request, claim)
    }

    pub(crate) fn native_home_receipt(
        namespace: &str,
        controller: &str,
        request: &HomeVolumeRequest,
        claim: &PersistentVolumeClaim,
    ) -> Result<HomeVolumeReceipt> {
        identity::validate_claim(namespace, controller, request, claim)
    }
    pub async fn infer_namespaced(
        namespace: impl Into<String>,
        controller: impl Into<String>,
    ) -> Result<Self> {
        let config = kube::Config::infer().await.map_err(|_| {
            AdapterError::Unavailable("durable home Kubernetes authority is unavailable".into())
        })?;
        let authority = config.cluster_url.to_string();
        let client = crate::kube_requests::client(config).map_err(|_| {
            AdapterError::Unavailable("durable home Kubernetes authority is unavailable".into())
        })?;
        Self::namespaced(client, namespace, controller, &authority)
    }

    pub fn namespaced(
        client: kube::Client,
        namespace: impl Into<String>,
        controller: impl Into<String>,
        api_authority: &str,
    ) -> Result<Self> {
        let namespace = namespace.into();
        let controller = controller.into();
        identity::validate_scope(&namespace, &controller)?;
        let scope = HomeVolumeScope::from_authority(
            "kubernetes-pvc-v1",
            &[api_authority, &namespace, &controller],
        )?;
        Ok(Self {
            provider: PersistentHomeProvider::new(client, namespace, controller, scope),
        })
    }

    pub async fn preflight(&self, policy: &HomeVolumePolicy) -> Result<()> {
        self.verify_template(policy).await?;
        self.provider
            .client()
            .apiserver_version()
            .await
            .map_err(|error| failure("read home volume authority", error))?;
        Ok(())
    }

    // formal: blocked — Read the exact initialized Home template. | Kubernetes and Sandbox Adapter verify_template | Validate the policy before reading, then preserve provider and qualification errors. | provider::home_volumes::tests::changed_or_unready_template_never_allocates_a_volume
    async fn verify_template(&self, policy: &HomeVolumePolicy) -> Result<()> {
        policy.validate()?;
        identity::validate_policy(policy)?;
        self.provider
            .verify_template(&policy.template_name, &policy.template_generation)
            .await
            .map_err(|error| match error {
                HomeTemplateError::Provider(error) => {
                    failure("read initialized home template", error)
                }
                HomeTemplateError::Unqualified => AdapterError::Rejected(
                    "initialized home template is unavailable or changed identity".into(),
                ),
            })
    }

    async fn read(&self, request: &HomeVolumeRequest) -> Result<Option<PersistentVolumeClaim>> {
        self.validate_request_scope(request)?;
        self.provider
            .read_claim(&identity::claim_name(request))
            .await
            .map_err(|error| failure("read durable home", error))
    }

    // formal: blocked — Recover the recorded claim or select between the two live routes. | Kubernetes and Sandbox Adapter home_allocation_observation | Read the exact retained receipt or observe ordinary and native in order, refusing double presence. | provider::home_volumes::tests::verify_never_recreates_a_missing_or_replaced_recorded_home
    async fn read_receipt(
        &self,
        request: &HomeVolumeRequest,
        receipt: Option<&HomeVolumeReceipt>,
    ) -> Result<Option<PersistentVolumeClaim>> {
        self.validate_request_scope(request)?;
        if let Some(receipt) = receipt {
            receipt.validate_for(request)?;
            // The receipt pins an adopted pool PVC's actual name and UID. The
            // identity validator additionally checks its original claim lineage.
            self.provider
                .read_claim(&receipt.storage_reference)
                .await
                .map_err(|error| failure("read recorded durable home", error))
        } else {
            let ordinary = self.read(request).await?;
            let adopted = Self::recover_native_claim(
                self.provider.claims(),
                self.provider.namespace(),
                self.provider.controller(),
                request,
            )
            .await?;
            match home_allocation_observation(ordinary, adopted) {
                HomeAllocationObservation::Absent => Ok(None),
                HomeAllocationObservation::Present(claim) => Ok(Some(claim)),
                HomeAllocationObservation::Conflicting => Err(AdapterError::Rejected(
                    "durable home has conflicting ordinary and native allocations".into(),
                )),
            }
        }
    }

    fn receipt(
        &self,
        request: &HomeVolumeRequest,
        claim: &PersistentVolumeClaim,
    ) -> Result<HomeVolumeReceipt> {
        self.validate_request_scope(request)?;
        identity::validate_claim(
            self.provider.namespace(),
            self.provider.controller(),
            request,
            claim,
        )
    }
}

#[async_trait::async_trait]
impl HomeVolumeStore for PersistentHomeVolumes {
    async fn delete_original_home(
        &self,
        original: &crate::HomeProvisionReceipt,
        operation_id: &str,
    ) -> Result<crate::HomeDeleteReceipt> {
        self.delete_home_acknowledged(original, operation_id).await
    }
    async fn observe_home_finality(
        &self,
        delete: &crate::HomeDeleteReceipt,
    ) -> Result<crate::HomeFinalityReceipt> {
        self.observe_home_claim_absence(delete).await
    }
    async fn prepare_receipted(
        &self,
        request: &HomeVolumeRequest,
        operation_id: &str,
    ) -> Result<crate::HomeProvisionReceipt> {
        self.plan_claim(request, Some(operation_id), true)
            .await?
            .finish()
            .await?
            .1
            .ok_or_else(|| {
                AdapterError::Unavailable("missing original Home acknowledgement".into())
            })
    }

    fn allocation_scope(&self) -> Option<HomeVolumeScope> {
        Some(self.provider.scope().clone())
    }
    // formal: blocked — Retire only captures of the exact original disk. | Kubernetes and Sandbox Adapter export_shapes_match | Preserve exporter, view and source order and the complete attachment comparison. | provider::home_volumes::snapshots::tests::home_retirement_removes_only_captures_of_the_exact_original_disk
    async fn remove_captures(&self, attachment: &HomeVolumeAttachment) -> Result<()> {
        use crate::{HomeSnapshotExportJobStore, HomeSnapshotStore, HomeSnapshotViewStore};
        attachment.receipt.validate_for(&attachment.request)?;
        self.validate_request_scope(&attachment.request)?;
        let expected = home_attachment_fields(attachment);
        for entry in self.export_job_inventory().await? {
            if export_shapes_match(
                &home_attachment_fields(&entry.request.export.snapshot.home),
                &expected,
            ) {
                self.remove_export_job(&entry.request, Some(&entry.receipt))
                    .await?;
            }
        }
        for entry in self.view_inventory().await? {
            if export_shapes_match(
                &home_attachment_fields(&entry.request.snapshot.home),
                &expected,
            ) {
                self.remove_view(&entry.request, Some(&entry.receipt))
                    .await?;
            }
        }
        for entry in self.snapshot_inventory().await? {
            if export_shapes_match(&home_attachment_fields(&entry.request.home), &expected) {
                self.remove_snapshot(&entry.request, Some(&entry.receipt))
                    .await?;
            }
        }
        Ok(())
    }

    async fn inventory(&self) -> Result<Vec<HomeVolumeAttachment>> {
        let mut cursor = HomeVolumeInventoryCursor::new(self.clone());
        loop {
            if let Some(items) = crate::InventoryCursor::advance(&mut cursor).await? {
                return Ok(items);
            }
        }
    }

    fn inventory_cursor(&self) -> Option<Box<dyn crate::InventoryCursor<HomeVolumeAttachment>>> {
        Some(Box::new(HomeVolumeInventoryCursor::new(self.clone())))
    }

    async fn prepare(&self, request: &HomeVolumeRequest) -> Result<HomeVolumeReceipt> {
        Ok(self
            .plan_claim(request, None, false)
            .await?
            .finish()
            .await?
            .0)
    }

    async fn plan_dispatch<'a>(
        &'a self,
        request: &'a HomeVolumeRequest,
        operation: &'a str,
    ) -> Result<crate::HomePreparation<'a>> {
        self.plan_claim(request, Some(operation), false).await
    }

    // formal: blocked — Check the live claim without recreating missing or replaced storage. | Kubernetes and Sandbox Adapter export_shapes_match | Require the original scope, initialized template, active claim and exact receipt before success. | provider::home_volumes::tests::verify_never_recreates_a_missing_or_replaced_recorded_home
    async fn verify(&self, attachment: &HomeVolumeAttachment) -> Result<()> {
        attachment.receipt.validate_for(&attachment.request)?;
        self.validate_request_scope(&attachment.request)?;
        self.verify_template(&attachment.request.policy).await?;
        let claim = self
            .read_receipt(&attachment.request, Some(&attachment.receipt))
            .await?
            .ok_or_else(|| {
                AdapterError::Rejected("the recorded durable home no longer exists".into())
            })?;
        let changed =
            || AdapterError::Rejected("the recorded durable home changed identity".into());
        if !home_recovered_claim_allowed(claim.metadata.deletion_timestamp.is_some()) {
            return Err(changed());
        }
        let observed = self.receipt(&attachment.request, &claim)?;
        if !export_shapes_match(
            &home_receipt_fields(&observed),
            &home_receipt_fields(&attachment.receipt),
        ) {
            return Err(changed());
        }
        Ok(())
    }

    // formal: blocked — Release the exact captured claim and check the actual reread. | Kubernetes and Sandbox Adapter export_release_complete | Require the original UID and version, preserve provider errors, and require exact finality. | provider::home_volumes::tests::removal_uses_both_preconditions_and_preserves_a_replacement
    async fn remove(
        &self,
        request: &HomeVolumeRequest,
        receipt: Option<&HomeVolumeReceipt>,
    ) -> Result<()> {
        self.validate_request_scope(request)?;
        if let Some(receipt) = receipt {
            receipt.validate_for(request)?;
        }
        let Some(claim) = self.read_receipt(request, receipt).await? else {
            return Ok(());
        };
        let captured = self.receipt(request, &claim)?;
        if receipt.is_some_and(|expected| {
            !export_shapes_match(
                &home_receipt_fields(expected),
                &home_receipt_fields(&captured),
            )
        }) {
            return Err(AdapterError::Rejected(
                "durable home cleanup target was replaced".into(),
            ));
        }
        if self
            .provider
            .release_claim(
                &claim,
                &captured.storage_reference,
                &captured.storage_generation,
            )
            .await
            .map_err(|error| match error {
                HomeVolumeReleaseError::MissingVersion => {
                    AdapterError::Rejected("durable home has no resource version".into())
                }
                HomeVolumeReleaseError::Provider(error) => {
                    failure("release exact durable home", error)
                }
            })?
        {
            return Ok(());
        }
        let observed = self.read_receipt(request, Some(&captured)).await?;
        if cma_sandbox_adapter::home_export_job_release_policy::export_release_complete(
            &captured.storage_generation,
            observed.as_ref().map(|claim| claim.metadata.uid.as_deref()),
        ) {
            Ok(())
        } else {
            Err(AdapterError::Unavailable(
                "durable home release is still pending".into(),
            ))
        }
    }
}

// formal: blocked — Classify the original Kubernetes failure. | kube::Error and Sandbox Adapter home_provider_rejection_status | Use the actual API status and retain the original error variants and messages. | provider::home_volumes::tests::home_provider_failure_preserves_exact_status_and_message
fn failure(operation: &str, error: kube::Error) -> AdapterError {
    let status = match error {
        kube::Error::Api(response) => Some(response.code),
        _ => None,
    };
    match home_provider_rejection_status(status) {
        Some(code) => AdapterError::Rejected(format!("{operation}: Kubernetes status {code}")),
        None => {
            AdapterError::Unavailable(format!("{operation}: Kubernetes request did not complete"))
        }
    }
}

#[cfg(test)]
#[path = "home_volumes_tests.rs"]
mod tests;

struct HomeVolumeInventoryCursor {
    store: PersistentHomeVolumes,
    inventory: HomeInventory<HomeVolumeAttachment>,
}

impl HomeVolumeInventoryCursor {
    // formal: no decision — Construct a checkpoint from the existing controller and retain the original store.
    fn new(store: PersistentHomeVolumes) -> Self {
        let inventory = HomeInventory::new(store.provider.controller());
        Self { store, inventory }
    }
}

#[async_trait::async_trait]
impl crate::InventoryCursor<HomeVolumeAttachment> for HomeVolumeInventoryCursor {
    // formal: blocked — Read and accept the next scoped Home inventory page. | Kubernetes list and Sandbox Adapter HomeInventory::accept_page | Keep the actual cursor unchanged on a partial or invalid page. | provider::home_volumes::tests::durable_home_cursor_retries_the_same_page_after_partial_validation
    async fn advance(&mut self) -> Result<Option<Vec<HomeVolumeAttachment>>> {
        use crate::inventory_cursor::{request, Child};

        let page = request(Child::RouteList, async {
            self.store
                .provider
                .claims()
                .list(self.inventory.list_params())
                .await
                .map_err(|error| failure("list durable home authority", error))
        })
        .await?;
        self.inventory
            .accept_page(page, |claim| {
                let request = identity::recorded_request(claim)?;
                let receipt = self.store.receipt(&request, claim)?;
                receipt.validate_for(&request)?;
                Ok((
                    request.volume_id.clone(),
                    HomeVolumeAttachment { request, receipt },
                ))
            })
            .map_err(|error| match error {
                HomeInventoryError::Claim(error) => error,
                HomeInventoryError::Rejected(message) => AdapterError::Rejected(message.into()),
            })
    }
}
