use crate::claim_inventory_policy::inventory_continuation;
use crate::runtime_dispatch_policy::{
    allocation_absence_version_allowed, dispatch_metadata_matches,
    allocation_name_observation, allocation_scope_matches, bound_runtime_incarnation_matches,
    contains_original_pod_owner,
    dispatch_marker_matches,
    owned_pod_count, pre_dispatch_list,
    pod_list_version, runtime_delete_list, AllocationNameObservation, PodListVersion,
    PreDispatchList, RetainedIncarnation, RuntimeDeleteList,
};

use super::*;
use cma_sandbox_contract::{
    provider_finality::{RuntimeFinalityReceipt, RuntimeProviderIncarnation, RuntimeProvisionReceipt},
    runtime_retirement::RuntimeAllocationAbsence,
};
use cma_runtime_wire::{
    provider_finality::{identifier, provider_request_digest},
    runtime_failure::WireValueError,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderFinalityError {
    Rejected(String),
    Unavailable(String),
    Unsupported(String),
    Provider(ProviderError),
}

impl From<ProviderError> for ProviderFinalityError {
    // formal: no decision — Carry the original typed provider error.
    fn from(value: ProviderError) -> Self {
        Self::Provider(value)
    }
}

impl From<WireValueError> for ProviderFinalityError {
    // formal: no decision — Retain the original typed Wire refusal and detail.
    fn from(value: WireValueError) -> Self {
        match value {
            WireValueError::Rejected(detail) => Self::Rejected(detail),
            WireValueError::Unavailable(detail) => Self::Unavailable(detail),
        }
    }
}

type Result<T> = std::result::Result<T, ProviderFinalityError>;

pub const DISPATCH_LABEL: &str = "cma/provider-dispatch";

pub struct PreDispatchObservation {
    resource_version: String,
    marker: String,
}

// formal: blocked — Generate the original checked dispatch marker. | Wire identifier and SHA-256 digest | Require identifier before hashing the original operation. | provider::reclaimer::finality::tests::pre_dispatch_list_rejects_existing_marker_or_incomplete_baseline
pub fn dispatch_marker(operation_id: &str) -> Result<String> {
    if !identifier(operation_id) {
        return Err(ProviderFinalityError::Rejected(
            "provider dispatch operation is invalid".into(),
        ));
    }
    Ok(format!(
        "d{}",
        &provider_request_digest(&operation_id)?[..60]
    ))
}

// formal: no decision — Borrow the fields tied to the original provider incarnation.
fn retained_incarnation(identity: &RuntimeProviderIncarnation) -> RetainedIncarnation<'_> {
    RetainedIncarnation {
        scope: identity.scope().as_str(),
        namespace: identity.namespace(),
        name: identity.name(),
        uid: identity.uid(),
        generation: identity.generation(),
        identity_digest: identity.identity_sha256(),
    }
}

impl BatchSandboxReclaimer {
    // formal: blocked — Read the pre-POST provider marker baseline. | Kubernetes list | Pass actual row count, pagination and version to pre_dispatch_list. | provider::reclaimer::finality::tests::pre_dispatch_list_rejects_existing_marker_or_incomplete_baseline
    pub async fn observe_before_dispatch(
        &self,
        operation_id: &str,
    ) -> Result<PreDispatchObservation> {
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
                return Err(ProviderFinalityError::Rejected(
                    "provider dispatch marker already exists or its inventory is incomplete".into(),
                ));
            }
            PreDispatchList::VersionMissing => {
                return Err(ProviderFinalityError::Unavailable(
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
    // formal: blocked — Require the original provider scope. | Wire scope | Propagate absence or typed scope validation unchanged. | provider::reclaimer::finality::tests::allocation_absence_rejects_changed_scope_before_any_absence_read
    pub fn require_finality_scope(&self) -> Result<()> {
        self.scope
            .as_ref()
            .ok_or_else(|| {
                ProviderFinalityError::Unsupported("runtime provider scope is unavailable".into())
            })?
            .validate()
            .map_err(Into::into)
    }
    // formal: blocked — Keep the original provider scope derivation. | Wire scope and hashing | Provide the exact authority and namespace to the Wire scope encoder. | provider::reclaimer::finality::tests::allocation_absence_rejects_changed_scope_before_any_absence_read
    pub fn with_finality_authority(mut self, api_authority: &str) -> std::result::Result<Self, ProviderError> {
        self.scope = Some(
            HomeVolumeScope::from_authority(
                "kubernetes-runtime-v1",
                &[api_authority, &self.namespace],
            )
            .map_err(|_| ProviderError::Malformed("runtime provider scope is invalid".into()))?,
        );
        Ok(self)
    }

    // formal: blocked — Bind the original captured identity and resource version. | Wire scope and Serde digest | Carry the unchanged capture fields and digest the complete original identity. | provider::reclaimer::finality::tests::binding_get_pins_uid_and_rejects_later_replacement_with_copied_labels_without_watch
    fn incarnation(&self, captured: &CapturedSandbox) -> Result<RuntimeProviderIncarnation> {
        Ok(RuntimeProviderIncarnation::new(
            self.scope.clone().ok_or_else(|| {
                ProviderFinalityError::Unsupported("runtime provider scope is unavailable".into())
            })?,
            self.namespace.clone(),
            captured.handle.0.clone(),
            captured.identity.uid.clone(),
            captured.identity.generation,
            captured.resource_version.clone(),
            provider_request_digest(&captured.identity)?,
        ))
    }

    // formal: blocked — Verify original provider metadata before making the receipt. | Kubernetes named GET and provider metadata decoding | Apply dispatch_marker_matches and dispatch_metadata_matches over the actual original metadata. | provider::reclaimer::finality::tests::binding_get_compares_encoded_hash_labels_to_canonical_request_metadata
    pub async fn capture_for_binding(
        &self,
        handle: &RuntimeHandle,
        operation_id: &str,
        request_sha256: &str,
        provider_response_sha256: &str,
        expected_metadata: &BTreeMap<String, String>,
        observation: PreDispatchObservation,
    ) -> Result<RuntimeProvisionReceipt> {
        if !dispatch_marker_matches(
            &observation.marker,
            &dispatch_marker(operation_id)?,
            expected_metadata.get(DISPATCH_LABEL).map(String::as_str),
        )
        {
            return Err(ProviderFinalityError::Rejected(
                "pre-dispatch observation belongs to another request".into(),
            ));
        }
        // The successful POST authorizes the logical handle. This namespaced
        // GET pins the incarnation CMA will adopt before binding or installation;
        // it makes no claim about the first-ever object behind that name.
        let captured = self
            .capture(handle)
            .await?
            .ok_or_else(|| ProviderFinalityError::Unavailable("runtime is absent before binding".into()))?;
        let mut actual_metadata = captured.identity.labels.clone();
        super::super::metadata::decode(&mut actual_metadata);
        if !dispatch_metadata_matches(expected_metadata.iter().map(|(key, expected)| {
            (expected.as_str(), actual_metadata.get(key).map(String::as_str))
        })) {
            return Err(ProviderFinalityError::Rejected(
                "runtime metadata does not match the dispatched request".into(),
            ));
        }
        let receipt = RuntimeProvisionReceipt::new(
            operation_id.to_owned(),
            request_sha256.to_owned(),
            provider_response_sha256.to_owned(),
            handle.clone(),
            self.incarnation(&captured)?,
            observation.resource_version,
        );
        receipt.validate()?;
        Ok(receipt)
    }

    // formal: blocked — Verify the original complete incarnation before use. | Kubernetes named GET and receipt validation | Apply bound_runtime_incarnation_matches to all original identity fields. | provider::reclaimer::finality::tests::binding_get_pins_uid_and_rejects_later_replacement_with_copied_labels_without_watch
    pub async fn require_bound_runtime(
        &self,
        original: &RuntimeProvisionReceipt,
    ) -> Result<()> {
        original.validate()?;
        let current = self
            .capture(original.handle())
            .await?
            .ok_or_else(|| ProviderFinalityError::Unavailable("bound runtime no longer exists".into()))?;
        let identity = self.incarnation(&current)?;
        if !bound_runtime_incarnation_matches(
            retained_incarnation(&identity),
            retained_incarnation(original.incarnation()),
        ) {
            return Err(ProviderFinalityError::Rejected(
                "bound provider runtime incarnation changed".into(),
            ));
        }
        Ok(())
    }

    /// Read the original allocation and its Pods in the recorded provider scope.
    /// A rebound name prevents release even if the original UID has disappeared.
    // formal: blocked — Retain the exact original allocation and Pod absence observations. | Kubernetes lists and Wire receipt | Apply allocation_scope_matches before the named reads and preserve both exact observation versions. | provider::reclaimer::finality::tests::allocation_absence_refuses_original_owner_after_unrelated_pods_and_references
    pub async fn observe_allocation_absence(
        &self,
        original: &RuntimeProvisionReceipt,
    ) -> Result<RuntimeAllocationAbsence> {
        original.validate()?;
        self.require_finality_scope()?;
        if !allocation_scope_matches(
            self.scope.as_ref().map(HomeVolumeScope::as_str),
            original.incarnation().scope().as_str(),
            (&self.namespace, original.incarnation().namespace()),
            original.handle().as_str(),
            original.incarnation().name(),
        ) {
            return Err(ProviderFinalityError::Rejected(
                "allocation absence belongs to another provider scope".into(),
            ));
        }
        self.require_allocation_name_absent(original.incarnation())
            .await?;
        let pods_version = self
            .absent_owned_pods(original.incarnation().uid())
            .await?
            .ok_or_else(|| {
                ProviderFinalityError::Unavailable("original allocation still owns Pods".into())
            })?;
        if !allocation_absence_version_allowed(&pods_version) {
            return Err(ProviderFinalityError::Unavailable(
                "Pod observation has no version".into(),
            ));
        }
        let runtime_version = self
            .require_allocation_name_absent(original.incarnation())
            .await?;
        Ok(RuntimeAllocationAbsence::new(
            original.incarnation().clone(),
            runtime_version,
            pods_version,
        ))
    }

    // formal: blocked — Require a complete named allocation observation. | Kubernetes list | Apply allocation_name_observation and allocation_absence_version_allowed to the returned row and version. | provider::reclaimer::finality::tests::allocation_absence_refuses_zero_version_before_the_next_read
    async fn require_allocation_name_absent(
        &self,
        original: &RuntimeProviderIncarnation,
    ) -> Result<String> {
        let rows = self
            .api
            .list(&ListParams::default().fields(&format!("metadata.name={}", original.name())))
            .await
            .map_err(|error| kube_error("observe original allocation name", error))?;
        match allocation_name_observation(
            rows.items.len(),
            rows.metadata.continue_.as_deref(),
            rows.items.first().and_then(|row| row.metadata.uid.as_deref()),
            original.uid(),
        ) {
            AllocationNameObservation::Incomplete => {
                return Err(ProviderFinalityError::Rejected(
                    "allocation absence listing is incomplete".into(),
                ));
            }
            AllocationNameObservation::OriginalPresent => {
                return Err(ProviderFinalityError::Unavailable(
                    "original allocation is still present".into(),
                ));
            }
            AllocationNameObservation::Replaced => {
                return Err(ProviderFinalityError::Rejected(
                    "original allocation name was replaced".into(),
                ));
            }
            AllocationNameObservation::Absent => {}
        }
        rows.metadata
            .resource_version
            .filter(|value| allocation_absence_version_allowed(value))
            .ok_or_else(|| {
                ProviderFinalityError::Unavailable("allocation observation has no version".into())
            })
    }

    // formal: blocked — Delete the captured runtime and await the original absence evidence. | Kubernetes DELETE and lists, Tokio timeout, Serde digest | Apply bound_runtime_incarnation_matches before DELETE and runtime_delete_list to each original observation. | provider::reclaimer::finality::tests::finality_requires_acknowledged_uid_delete_and_complete_absence
    pub async fn finalize_bound_runtime(
        &self,
        original: &RuntimeProvisionReceipt,
        operation_id: &str,
    ) -> Result<RuntimeFinalityReceipt> {
        original.validate()?;
        if !identifier(operation_id) {
            return Err(ProviderFinalityError::Rejected("delete operation is invalid".into()));
        }
        let captured = self.capture(original.handle()).await?.ok_or_else(|| {
            ProviderFinalityError::Unavailable(
                "no bound provider runtime is available for receipted deletion".into(),
            )
        })?;
        let identity = self.incarnation(&captured)?;
        if !bound_runtime_incarnation_matches(
            retained_incarnation(&identity),
            retained_incarnation(original.incarnation()),
        ) {
            return Err(ProviderFinalityError::Rejected(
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
            |value| provider_request_digest(&value),
            |value| provider_request_digest(&value),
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
                    original.incarnation().uid(),
                    rows.metadata.resource_version.as_deref(),
                ) {
                    RuntimeDeleteList::Incomplete => {
                        return Err(ProviderFinalityError::Rejected(
                            "runtime absence listing is incomplete".into(),
                        ));
                    }
                    RuntimeDeleteList::OriginalPresent => {
                        tokio::time::sleep(DELETE_CONFIRM_POLL).await;
                        continue;
                    }
                    RuntimeDeleteList::VersionMissing => {
                        return Err(ProviderFinalityError::Unavailable(
                            "runtime absence has no observation version".into(),
                        ));
                    }
                    RuntimeDeleteList::ObservePods(version) => version.to_owned(),
                };
                if let Some(pod_version) = self.absent_owned_pods(original.incarnation().uid()).await?
                {
                    return Ok((runtime_version, pod_version));
                }
                tokio::time::sleep(DELETE_CONFIRM_POLL).await;
            }
        })
        .await
        .map_err(|_| {
            ProviderFinalityError::Unavailable("bound provider runtime finality is still pending".into())
        })??;
        let receipt = RuntimeFinalityReceipt::new(
            original.clone(),
            operation_id.to_owned(),
            captured.resource_version,
            response_sha256,
            runtime_version,
            pod_version,
        );
        receipt.validate()?;
        Ok(receipt)
    }

    // formal: blocked — Read every owned Pod page at the original version. | Kubernetes list and BTreeSet | Apply pod_list_version, owned_pod_count, contains_original_pod_owner and inventory_continuation to actual pages. | provider::reclaimer::finality::tests::allocation_absence_refuses_a_nonconsecutive_repeated_cursor
    async fn absent_owned_pods(&self, owner_uid: &str) -> Result<Option<String>> {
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
                    return Err(ProviderFinalityError::Unavailable(
                        "pod absence has no observation version".into(),
                    ));
                }
                PodListVersion::Changed => {
                    return Err(ProviderFinalityError::Unavailable(
                        "pod inventory changed during observation".into(),
                    ));
                }
                PodListVersion::Accepted(version) => version.to_owned(),
            };
            version = Some(current);
            count = owned_pod_count(count, page.items.len()).ok_or_else(|| {
                ProviderFinalityError::Unavailable("pod inventory exceeded finality bound".into())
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
                return Err(ProviderFinalityError::Unavailable(
                    "pod inventory did not advance".into(),
                ));
            }
            params = params.continue_token(cursor);
        }
    }
}

#[cfg(test)]
#[path = "runtime_finality_tests.rs"]
mod tests;
