use cma_sandbox_adapter::claim_inventory_policy::inventory_continuation;
use cma_sandbox_adapter::runtime_dispatch_policy::{
    allocation_absence_version_allowed, dispatch_metadata_matches,
    allocation_name_observation, allocation_scope_matches, bound_runtime_incarnation_matches,
    contains_original_pod_owner,
    dispatch_marker_matches,
    owned_pod_count, pre_dispatch_list,
    pod_list_version, runtime_delete_list, AllocationNameObservation, PodListVersion,
    PreDispatchList, RetainedIncarnation, RuntimeDeleteList,
};

use super::*;
use crate::{
    AdapterError, RuntimeAllocationAbsence, RuntimeFinalityReceipt, RuntimeProviderIncarnation,
    RuntimeProvisionReceipt,
};

pub(crate) const DISPATCH_LABEL: &str = "cma/provider-dispatch";

pub(crate) struct PreDispatchObservation {
    resource_version: String,
    marker: String,
}

#[cfg(test)]
#[path = "runtime_finality_tests.rs"]
mod tests;

pub(crate) fn dispatch_marker(operation_id: &str) -> crate::Result<String> {
    if !crate::provider_finality::identifier(operation_id) {
        return Err(AdapterError::Rejected(
            "provider dispatch operation is invalid".into(),
        ));
    }
    Ok(format!(
        "d{}",
        &crate::provider_request_digest(&operation_id)?[..60]
    ))
}

// formal: no decision — Borrow the fields tied to the original provider incarnation.
fn retained_incarnation(identity: &RuntimeProviderIncarnation) -> RetainedIncarnation<'_> {
    RetainedIncarnation {
        scope: identity.scope.as_str(),
        namespace: &identity.namespace,
        name: &identity.name,
        uid: &identity.uid,
        generation: identity.generation,
        identity_digest: &identity.identity_sha256,
    }
}

impl BatchSandboxReclaimer {
    pub(crate) async fn observe_before_dispatch(
        &self,
        operation_id: &str,
    ) -> crate::Result<PreDispatchObservation> {
        self.require_finality_scope()?;
        let marker = dispatch_marker(operation_id)?;
        let rows = self
            .api
            .list(
                &ListParams::default()
                    .labels(&format!("{DISPATCH_LABEL}={marker}"))
                    .limit(2),
            )
            .await
            .map_err(|error| kube_error("observe runtime dispatch marker before POST", error))?;
        let resource_version = match pre_dispatch_list(
            rows.items.len(),
            rows.metadata.continue_.as_deref(),
            rows.metadata.resource_version.as_deref(),
        ) {
            PreDispatchList::Conflict => {
                return Err(AdapterError::Rejected(
                    "provider dispatch marker already exists or its inventory is incomplete".into(),
                ));
            }
            PreDispatchList::VersionMissing => {
                return Err(AdapterError::Unavailable(
                    "pre-dispatch observation has no version".into(),
                ));
            }
            PreDispatchList::Observed(version) => version.to_owned(),
        };
        Ok(PreDispatchObservation {
            resource_version,
            marker,
        })
    }
    pub(crate) fn require_finality_scope(&self) -> crate::Result<()> {
        self.scope
            .as_ref()
            .ok_or_else(|| {
                AdapterError::Unsupported("runtime provider scope is unavailable".into())
            })?
            .validate()
            .map_err(Into::into)
    }
    pub fn with_finality_authority(mut self, api_authority: &str) -> Result<Self, ProviderError> {
        self.scope = Some(
            crate::HomeVolumeScope::from_authority(
                "kubernetes-runtime-v1",
                &[api_authority, &self.namespace],
            )
            .map_err(|_| ProviderError::Malformed("runtime provider scope is invalid".into()))?,
        );
        Ok(self)
    }

    fn incarnation(&self, captured: &CapturedSandbox) -> crate::Result<RuntimeProviderIncarnation> {
        Ok(RuntimeProviderIncarnation {
            scope: self.scope.clone().ok_or_else(|| {
                AdapterError::Unsupported("runtime provider scope is unavailable".into())
            })?,
            namespace: self.namespace.clone(),
            name: captured.handle.0.clone(),
            uid: captured.identity.uid.clone(),
            generation: captured.identity.generation,
            binding_resource_version: captured.resource_version.clone(),
            identity_sha256: crate::provider_request_digest(&captured.identity)?,
        })
    }

    pub(crate) async fn capture_for_binding(
        &self,
        handle: &RuntimeHandle,
        operation_id: &str,
        request_sha256: &str,
        provider_response_sha256: &str,
        expected_metadata: &BTreeMap<String, String>,
        observation: PreDispatchObservation,
    ) -> crate::Result<RuntimeProvisionReceipt> {
        if !dispatch_marker_matches(
            &observation.marker,
            &dispatch_marker(operation_id)?,
            expected_metadata.get(DISPATCH_LABEL).map(String::as_str),
        )
        {
            return Err(AdapterError::Rejected(
                "pre-dispatch observation belongs to another request".into(),
            ));
        }
        // The successful POST authorizes the logical handle. This namespaced
        // GET pins the incarnation CMA will adopt before binding or installation;
        // it makes no claim about the first-ever object behind that name.
        let captured = self
            .capture(handle)
            .await?
            .ok_or_else(|| AdapterError::Unavailable("runtime is absent before binding".into()))?;
        let mut actual_metadata = captured.identity.labels.clone();
        crate::provider::metadata::decode(&mut actual_metadata);
        if !dispatch_metadata_matches(expected_metadata.iter().map(|(key, expected)| {
            (expected.as_str(), actual_metadata.get(key).map(String::as_str))
        })) {
            return Err(AdapterError::Rejected(
                "runtime metadata does not match the dispatched request".into(),
            ));
        }
        let receipt = RuntimeProvisionReceipt {
            operation_id: operation_id.to_owned(),
            request_sha256: request_sha256.to_owned(),
            provider_response_sha256: provider_response_sha256.to_owned(),
            handle: handle.clone(),
            incarnation: self.incarnation(&captured)?,
            pre_dispatch_list_version: observation.resource_version,
        };
        receipt.validate()?;
        Ok(receipt)
    }

    pub(crate) async fn require_bound_runtime(
        &self,
        original: &RuntimeProvisionReceipt,
    ) -> crate::Result<()> {
        original.validate()?;
        let current = self
            .capture(original.handle())
            .await?
            .ok_or_else(|| AdapterError::Unavailable("bound runtime no longer exists".into()))?;
        let identity = self.incarnation(&current)?;
        if !bound_runtime_incarnation_matches(
            retained_incarnation(&identity),
            retained_incarnation(&original.incarnation),
        ) {
            return Err(AdapterError::Rejected(
                "bound provider runtime incarnation changed".into(),
            ));
        }
        Ok(())
    }

    /// Read the original allocation and its Pods in the recorded provider scope.
    /// A rebound name prevents release even if the original UID has disappeared.
    pub async fn observe_allocation_absence(
        &self,
        original: &RuntimeProvisionReceipt,
    ) -> crate::Result<RuntimeAllocationAbsence> {
        original.validate()?;
        self.require_finality_scope()?;
        if !allocation_scope_matches(
            self.scope.as_ref().map(crate::HomeVolumeScope::as_str),
            original.incarnation.scope.as_str(),
            (&self.namespace, &original.incarnation.namespace),
            original.handle().as_str(),
            &original.incarnation.name,
        ) {
            return Err(AdapterError::Rejected(
                "allocation absence belongs to another provider scope".into(),
            ));
        }
        self.require_allocation_name_absent(&original.incarnation)
            .await?;
        let pods_version = self
            .absent_owned_pods(&original.incarnation.uid)
            .await?
            .ok_or_else(|| {
                AdapterError::Unavailable("original allocation still owns Pods".into())
            })?;
        if !allocation_absence_version_allowed(&pods_version) {
            return Err(AdapterError::Unavailable(
                "Pod observation has no version".into(),
            ));
        }
        let runtime_version = self
            .require_allocation_name_absent(&original.incarnation)
            .await?;
        Ok(RuntimeAllocationAbsence {
            original: original.incarnation.clone(),
            runtime_version,
            pods_version,
        })
    }

    async fn require_allocation_name_absent(
        &self,
        original: &RuntimeProviderIncarnation,
    ) -> crate::Result<String> {
        let rows = self
            .api
            .list(&ListParams::default().fields(&format!("metadata.name={}", original.name)))
            .await
            .map_err(|error| kube_error("observe original allocation name", error))?;
        match allocation_name_observation(
            rows.items.len(),
            rows.metadata.continue_.as_deref(),
            rows.items.first().and_then(|row| row.metadata.uid.as_deref()),
            &original.uid,
        ) {
            AllocationNameObservation::Incomplete => {
                return Err(AdapterError::Rejected(
                    "allocation absence listing is incomplete".into(),
                ));
            }
            AllocationNameObservation::OriginalPresent => {
                return Err(AdapterError::Unavailable(
                    "original allocation is still present".into(),
                ));
            }
            AllocationNameObservation::Replaced => {
                return Err(AdapterError::Rejected(
                    "original allocation name was replaced".into(),
                ));
            }
            AllocationNameObservation::Absent => {}
        }
        rows.metadata
            .resource_version
            .filter(|value| allocation_absence_version_allowed(value))
            .ok_or_else(|| {
                AdapterError::Unavailable("allocation observation has no version".into())
            })
    }

    pub(crate) async fn finalize_bound_runtime(
        &self,
        original: &RuntimeProvisionReceipt,
        operation_id: &str,
    ) -> crate::Result<RuntimeFinalityReceipt> {
        original.validate()?;
        if !crate::provider_finality::identifier(operation_id) {
            return Err(AdapterError::Rejected("delete operation is invalid".into()));
        }
        let captured = self.capture(original.handle()).await?.ok_or_else(|| {
            AdapterError::Unavailable(
                "no bound provider runtime is available for receipted deletion".into(),
            )
        })?;
        let identity = self.incarnation(&captured)?;
        if !bound_runtime_incarnation_matches(
            retained_incarnation(&identity),
            retained_incarnation(&original.incarnation),
        ) {
            return Err(AdapterError::Rejected(
                "provider finality target was replaced".into(),
            ));
        }
        let params = DeleteParams {
            grace_period_seconds: Some(0),
            propagation_policy: Some(kube::api::PropagationPolicy::Foreground),
            preconditions: Some(Preconditions {
                uid: Some(captured.identity.uid.clone()),
                resource_version: Some(captured.resource_version.clone()),
            }),
            ..DeleteParams::default()
        };
        // Missing/lost responses never become receipts from later observations.
        let response = self
            .api
            .delete(original.handle().as_str(), &params)
            .await
            .map_err(|error| kube_error("delete bound provider runtime", error))?;
        let response_sha256 = response.either(
            |value| crate::provider_request_digest(&value),
            |value| crate::provider_request_digest(&value),
        )?;
        let (runtime_version, pod_version) = tokio::time::timeout(DELETE_CONFIRM_TIMEOUT, async {
            loop {
                let rows = self
                    .api
                    .list(
                        &ListParams::default()
                            .fields(&format!("metadata.name={}", original.handle().as_str())),
                    )
                    .await
                    .map_err(|error| kube_error("observe bound runtime absence", error))?;
                let runtime_version = match runtime_delete_list(
                    rows.items.len(),
                    rows.metadata.continue_.as_deref(),
                    rows.items.first().and_then(|row| row.metadata.uid.as_deref()),
                    &original.incarnation.uid,
                    rows.metadata.resource_version.as_deref(),
                ) {
                    RuntimeDeleteList::Incomplete => {
                        return Err(AdapterError::Rejected(
                            "runtime absence listing is incomplete".into(),
                        ));
                    }
                    RuntimeDeleteList::OriginalPresent => {
                        tokio::time::sleep(DELETE_CONFIRM_POLL).await;
                        continue;
                    }
                    RuntimeDeleteList::VersionMissing => {
                        return Err(AdapterError::Unavailable(
                            "runtime absence has no observation version".into(),
                        ));
                    }
                    RuntimeDeleteList::ObservePods(version) => version.to_owned(),
                };
                if let Some(pod_version) = self.absent_owned_pods(&original.incarnation.uid).await?
                {
                    return Ok((runtime_version, pod_version));
                }
                tokio::time::sleep(DELETE_CONFIRM_POLL).await;
            }
        })
        .await
        .map_err(|_| {
            AdapterError::Unavailable("bound provider runtime finality is still pending".into())
        })??;
        let receipt = RuntimeFinalityReceipt {
            original: original.clone(),
            delete_operation_id: operation_id.to_owned(),
            delete_resource_version: captured.resource_version,
            delete_response_sha256: response_sha256,
            absent_runtime_list_version: runtime_version,
            absent_owned_pods_list_version: pod_version,
        };
        receipt.validate()?;
        Ok(receipt)
    }

    async fn absent_owned_pods(&self, owner_uid: &str) -> crate::Result<Option<String>> {
        let mut params = ListParams::default().limit(200);
        let mut cursors = std::collections::BTreeSet::new();
        let mut version = None;
        let mut count = 0;
        loop {
            let page = self
                .pods
                .list(&params)
                .await
                .map_err(|error| kube_error("observe bound runtime owned pods", error))?;
            let current = match pod_list_version(
                version.as_deref(),
                page.metadata.resource_version.as_deref(),
            ) {
                PodListVersion::Missing => {
                    return Err(AdapterError::Unavailable(
                        "pod absence has no observation version".into(),
                    ));
                }
                PodListVersion::Changed => {
                    return Err(AdapterError::Unavailable(
                        "pod inventory changed during observation".into(),
                    ));
                }
                PodListVersion::Accepted(version) => version.to_owned(),
            };
            version = Some(current);
            count = owned_pod_count(count, page.items.len()).ok_or_else(|| {
                AdapterError::Unavailable("pod inventory exceeded finality bound".into())
            })?;
            let observed_owners = page.items.iter().flat_map(|pod| {
                pod.metadata
                    .owner_references
                    .iter()
                    .flatten()
                    .map(|owner| owner.uid.as_str())
            });
            if contains_original_pod_owner(observed_owners, owner_uid) {
                return Ok(None);
            }
            let Some(cursor) = inventory_continuation(page.metadata.continue_.as_deref()) else {
                return Ok(version);
            };
            if !cursors.insert(cursor.to_owned()) {
                return Err(AdapterError::Unavailable(
                    "pod inventory did not advance".into(),
                ));
            }
            params = params.continue_token(cursor);
        }
    }
}
