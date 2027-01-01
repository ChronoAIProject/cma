use std::collections::BTreeMap;
use std::time::Duration;

use k8s_openapi::apimachinery::pkg::apis::meta::v1::OwnerReference;
use kube::api::{Api, DeleteParams, DynamicObject, ListParams, Preconditions};
use kube::core::{ApiResource, GroupVersionKind};

use cma_runtime_wire::{home_volume::HomeVolumeScope, runtime::RuntimeHandle};

use super::model::ProviderError;
use super::reclaimer_capture_fields::{reclaimer_capture_fields, ReclaimerCaptureFields};
use super::reclaimer_capture_scope::{reclaimer_capture_scope, ReclaimerCaptureScope, ReclaimerLabels};
use super::reclaimer_confirmation::{reclaimer_confirmation, ReclaimerConfirmation};
use super::reclaimer_delete_failure::{reclaimer_delete_failure, ReclaimerDeleteFailure};
use super::reclaimer_refresh::{reclaimer_refresh, ReclaimerIdentity};
use super::home_export_job_shape::ExportShapeField;
#[path = "runtime_finality.rs"]
pub mod finality;

const SANDBOX_ID_LABEL: &str = "opensandbox.io/id";
const CREATOR_LABEL: &str = "cma/control-plane";
const GROUP: &str = "sandbox.opensandbox.io";
const VERSION: &str = "v1alpha1";
const KIND: &str = "BatchSandbox";
const PLURAL: &str = "batchsandboxes";
const DELETE_CONFIRM_TIMEOUT: Duration = Duration::from_secs(30);
const DELETE_CONFIRM_POLL: Duration = Duration::from_millis(250);
const DELETE_ATTEMPTS: usize = 3;

/// Namespaced, preconditioned access to provider-owned sandbox resources.
#[derive(Clone)]
pub struct BatchSandboxReclaimer {
    api: Api<DynamicObject>,
    pods: Api<k8s_openapi::api::core::v1::Pod>,
    scope: Option<HomeVolumeScope>,
    namespace: String,
    expected_creator: Option<String>,
}

#[derive(Clone)]
pub struct CapturedSandbox {
    pub(crate) handle: RuntimeHandle,
    resource_version: String,
    identity: DeletionIdentity,
}

#[derive(Clone, PartialEq, serde::Serialize)]
struct DeletionIdentity {
    uid: String,
    generation: i64,
    labels: BTreeMap<String, String>,
    owner_references: Vec<OwnerReference>,
    spec: serde_json::Value,
}

// formal: blocked — Project the complete ordered captured labels and owner references. | Kubernetes OwnerReference and BTreeMap iteration | Carry the original count, keys, values, every owner field and the presence and value of its optional flags. | provider::reclaimer_tests::delete_never_refreshes_changed_identity_ownership_generation_or_spec
fn identity_shape(identity: &DeletionIdentity) -> Vec<ExportShapeField<'_>> {
    use ExportShapeField::{Count, Flag, Presence, Text};
    let mut fields = vec![Count(identity.labels.len())];
    for (key, value) in &identity.labels {
        fields.extend([Text(key), Text(value)]);
    }
    fields.push(Count(identity.owner_references.len()));
    for owner in &identity.owner_references {
        fields.extend([
            Text(&owner.api_version),
            Text(&owner.kind),
            Text(&owner.name),
            Text(&owner.uid),
            Presence(owner.controller.is_some()),
            Flag(owner.controller.unwrap_or_default()),
            Presence(owner.block_owner_deletion.is_some()),
            Flag(owner.block_owner_deletion.unwrap_or_default()),
        ]);
    }
    fields
}

impl BatchSandboxReclaimer {
    // formal: blocked — Infer the same provider authority and namespaced client. | kube configuration and transport | Construct the original scoped reader before any deletion. | provider::reclaimer_tests::delete_accepts_only_kubernetes_confirmed_absence
    pub async fn infer() -> Result<Self, ProviderError> {
        let config = kube::Config::infer().await.map_err(|error| {
            ProviderError::Unreachable(format!(
                "infer Kubernetes configuration for fenced sandbox cleanup: {error}"
            ))
        })?;
        let namespace = config.default_namespace.clone();
        let authority = config.cluster_url.to_string();
        let client = crate::connection::standard_client(config).map_err(|error| {
            ProviderError::Unreachable(format!(
                "build Kubernetes client for fenced sandbox cleanup: {error}"
            ))
        })?;
        Self::namespaced(client, namespace).with_finality_authority(&authority)
    }

    // formal: blocked — Infer the provider authority in the requested namespace. | kube configuration and transport | Use the original namespace and standard transport. | provider::reclaimer_tests::delete_accepts_only_kubernetes_confirmed_absence
    pub async fn infer_namespaced(namespace: impl Into<String>) -> Result<Self, ProviderError> {
        let namespace = namespace.into();
        let config = kube::Config::infer().await.map_err(|error| {
            ProviderError::Unreachable(format!(
                "infer Kubernetes configuration for fenced sandbox cleanup: {error}"
            ))
        })?;
        let authority = config.cluster_url.to_string();
        let client = crate::connection::standard_client(config).map_err(|error| {
            ProviderError::Unreachable(format!(
                "build Kubernetes client for fenced sandbox cleanup: {error}"
            ))
        })?;
        Self::namespaced(client, namespace).with_finality_authority(&authority)
    }

    // formal: blocked — Construct both namespaced readers for the original resources. | Kubernetes namespaced API client | Use the exact original namespace and BatchSandbox resource kind for the readers. | provider::reclaimer_tests::delete_accepts_only_kubernetes_confirmed_absence
    pub fn namespaced(client: kube::Client, namespace: impl Into<String>) -> Self {
        let namespace = namespace.into();
        let resource =
            ApiResource::from_gvk_with_plural(&GroupVersionKind::gvk(GROUP, VERSION, KIND), PLURAL);
        Self {
            api: Api::namespaced_with(client.clone(), &namespace, &resource),
            pods: Api::namespaced(client, &namespace),
            scope: None,
            namespace,
            expected_creator: None,
        }
    }

    #[must_use]
    // formal: no decision — Store the exact optional creator restriction.
    pub fn for_creator(mut self, creator: impl Into<String>) -> Self {
        self.expected_creator = Some(creator.into());
        self
    }

    // formal: no decision — Borrow the original namespace.
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    /// Prove the namespaced resource API is readable before accepting traffic.
    // formal: blocked — Require the configured namespace to be readable. | Kubernetes list | Send the original one-row request and retain the provider refusal. | provider::tests::deferred_cleanup_authority_gates_create_and_discovery_across_clones
    pub async fn preflight_cleanup_authority(&self) -> Result<(), ProviderError> {
        self.api
            .list(&ListParams::default().limit(1))
            .await
            .map(|_| ())
            .map_err(|error| kube_error("list one BatchSandbox during preflight", error))
    }

    // formal: blocked — Read and validate the original named provider object. | Kubernetes named GET | Pass the returned object to the checked scope and capture-field decisions. | provider::reclaimer_tests::delete_refuses_missing_identity_evidence_on_capture_or_conflict
    pub async fn capture(
        &self,
        handle: &RuntimeHandle,
    ) -> Result<Option<CapturedSandbox>, ProviderError> {
        let Some(object) = self
            .api
            .get_opt(handle.as_str())
            .await
            .map_err(|error| kube_error("read BatchSandbox before fenced deletion", error))?
        else {
            return Ok(None);
        };
        self.capture_object(object, handle).map(Some)
    }

    // formal: blocked — Populate a capture from the checked original provider fields. | Kubernetes metadata and Serde JSON object projection | Validate scope before selecting the original UID, resource version, generation and object spec. | provider::reclaimer_tests::delete_refuses_missing_identity_evidence_on_capture_or_conflict
    fn capture_object(
        &self,
        object: DynamicObject,
        handle: &RuntimeHandle,
    ) -> Result<CapturedSandbox, ProviderError> {
        self.verify(&object, handle)?;
        let spec = object.data.get("spec").filter(|value| value.is_object());
        let (uid, resource_version, generation, spec) = match reclaimer_capture_fields(
            object.metadata.uid.as_deref(),
            object.metadata.resource_version.as_deref(),
            object.metadata.generation,
            spec,
        ) {
            ReclaimerCaptureFields::Captured(uid, version, generation, spec) => {
                (uid.to_owned(), version.to_owned(), generation, spec.clone())
            }
            ReclaimerCaptureFields::MissingUid => {
                return Err(missing_identity_field(handle, "Kubernetes UID"));
            }
            ReclaimerCaptureFields::MissingVersion => {
                return Err(missing_identity_field(handle, "Kubernetes resourceVersion"));
            }
            ReclaimerCaptureFields::MissingGeneration => {
                return Err(missing_identity_field(handle, "positive Kubernetes generation"));
            }
            ReclaimerCaptureFields::MissingObjectSpec => {
                return Err(missing_identity_field(handle, "specification"));
            }
        };
        Ok(CapturedSandbox {
            handle: handle.clone(),
            resource_version,
            identity: DeletionIdentity {
                uid,
                generation,
                labels: object.metadata.labels.unwrap_or_default(),
                owner_references: object.metadata.owner_references.unwrap_or_default(),
                spec,
            },
        })
    }

    // formal: blocked — Use the captured preconditions and retain them across checked retries. | Kubernetes DELETE and GET, Tokio timeout, JSON and owner reference equality | Apply reclaimer_delete_failure and reclaimer_confirmation to the actual responses and require reclaimer_refresh over the original identity and opaque typed equality results. | provider::reclaimer_tests::delete_refreshes_only_resource_version_after_status_conflict
    pub async fn delete(&self, mut captured: CapturedSandbox) -> Result<(), ProviderError> {
        for attempt in 0..DELETE_ATTEMPTS {
            let params = DeleteParams {
                grace_period_seconds: Some(0),
                propagation_policy: Some(kube::api::PropagationPolicy::Foreground),
                preconditions: Some(Preconditions {
                    uid: Some(captured.identity.uid.clone()),
                    resource_version: Some(captured.resource_version.clone()),
                }),
                ..DeleteParams::default()
            };
            match self.api.delete(captured.handle.as_str(), &params).await {
                Ok(_) => break,
                Err(error) => {
                    let status = match &error {
                        kube::Error::Api(response) => Some((response.code, response.reason.as_str())),
                        _ => None,
                    };
                    match reclaimer_delete_failure(status, attempt, DELETE_ATTEMPTS) {
                        ReclaimerDeleteFailure::ConfirmedAbsent => return Ok(()),
                        ReclaimerDeleteFailure::Refresh => {
                            // A status conflict must not redirect deletion to a new incarnation.
                            let Some(current) = self.capture(&captured.handle).await? else {
                                return Ok(());
                            };
                            let previous = &captured.identity;
                            let observed = &current.identity;
                            captured.resource_version = reclaimer_refresh(
                                ReclaimerIdentity { uid: &previous.uid, generation: previous.generation },
                                ReclaimerIdentity { uid: &observed.uid, generation: observed.generation },
                                &identity_shape(previous),
                                &identity_shape(observed),
                                previous.spec == observed.spec,
                                current.resource_version,
                            )
                            .ok_or_else(|| identity_mismatch(
                                &captured.handle,
                                "identity, generation, ownership or specification changed during fenced deletion",
                            ))?;
                        }
                        ReclaimerDeleteFailure::Refuse => {
                            return Err(kube_error(
                                "delete BatchSandbox with identity preconditions",
                                error,
                            ));
                        }
                    }
                }
            }
        }

        tokio::time::timeout(DELETE_CONFIRM_TIMEOUT, async {
            loop {
                let current = self
                    .api
                    .get_opt(captured.handle.as_str())
                    .await
                    .map_err(|error| kube_error("confirm fenced BatchSandbox deletion", error))?;
                let observed_uid = current.as_ref().map(|object| object.metadata.uid.as_deref());
                match reclaimer_confirmation(&captured.identity.uid, observed_uid) {
                    ReclaimerConfirmation::Absent => return Ok(()),
                    ReclaimerConfirmation::MissingUid => {
                        return Err(missing_identity_field(
                            &captured.handle,
                            "Kubernetes UID during deletion confirmation",
                        ));
                    }
                    ReclaimerConfirmation::WaitForOriginal => {
                        tokio::time::sleep(DELETE_CONFIRM_POLL).await;
                    }
                }
            }
        })
        .await
        .map_err(|_| {
            ProviderError::Unreachable(format!(
                "BatchSandbox {} was not confirmed deleted within {} seconds",
                captured.handle.0,
                DELETE_CONFIRM_TIMEOUT.as_secs()
            ))
        })?
    }

    // formal: blocked — Project the actual names and label values to the checked capture rule. | Kubernetes DynamicObject and BTreeMap label lookup | Preserve the original scope, labels, provider identity and creator refusal order. | provider::reclaimer_tests::delete_never_refreshes_changed_identity_ownership_generation_or_spec
    fn verify(&self, object: &DynamicObject, handle: &RuntimeHandle) -> Result<(), ProviderError> {
        let labels = object.metadata.labels.as_ref().map(|labels| ReclaimerLabels {
            sandbox: labels.get(SANDBOX_ID_LABEL).map(String::as_str),
            creator: labels.get(CREATOR_LABEL).map(String::as_str),
        });
        let detail = match reclaimer_capture_scope(
            (handle.as_str(), &self.namespace),
            self.expected_creator.as_deref(),
            object.metadata.name.as_deref(),
            object.metadata.namespace.as_deref(),
            labels,
        ) {
            ReclaimerCaptureScope::Qualified => return Ok(()),
            ReclaimerCaptureScope::ScopeChanged => {
                "name or namespace differs from the captured provider object"
            }
            ReclaimerCaptureScope::MissingLabels => "has no provider labels",
            ReclaimerCaptureScope::ProviderIdChanged => "does not carry its provider id label",
            ReclaimerCaptureScope::CreatorChanged => "does not carry the expected creator label",
        };
        Err(identity_mismatch(handle, detail))
    }
}

// formal: no decision — Render the original missing identity field name.
fn missing_identity_field(handle: &RuntimeHandle, field: &str) -> ProviderError {
    ProviderError::Malformed(format!("BatchSandbox {} has no {field}", handle.0))
}

// formal: no decision — Render the original captured handle and diagnostic.
fn identity_mismatch(handle: &RuntimeHandle, detail: &str) -> ProviderError {
    ProviderError::IdentityMismatch(format!("BatchSandbox {} {detail}", handle.0))
}

// formal: blocked — Preserve the original kube error variant and detail. | kube error and formatting | API errors keep the actual status code and other transport errors stay unreachable. | provider::reclaimer_tests::delete_never_retries_permission_errors_or_unbounded_conflicts
fn kube_error(operation: &str, error: kube::Error) -> ProviderError {
    match error {
        kube::Error::Api(response) => ProviderError::Rejected {
            status: response.code,
            detail: format!("{operation}: {}", response.message),
        },
        other => ProviderError::Unreachable(format!("{operation}: {other}")),
    }
}
