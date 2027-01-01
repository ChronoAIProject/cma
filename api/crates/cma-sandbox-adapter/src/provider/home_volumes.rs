use cma_runtime_wire::home_volume::HomeVolumeScope;
use k8s_openapi::api::core::v1::{PersistentVolumeClaim, Pod};
use kube::{
    api::{Api, DeleteParams, DynamicObject, Preconditions},
    core::{ApiResource, GroupVersionKind},
    Client,
};

use super::{
    home_export_job_release_policy::export_delete_not_found,
    home_volume_store_policy::{home_claim_release, home_template_qualified, HomeClaimRelease},
};

#[derive(Clone)]
pub struct PersistentHomeProvider {
    client: Client,
    claims: Api<PersistentVolumeClaim>,
    templates: Api<DynamicObject>,
    export_pods: Api<Pod>,
    namespace: String,
    controller: String,
    scope: HomeVolumeScope,
}

pub enum HomeVolumeReleaseError {
    MissingVersion,
    Provider(kube::Error),
}

pub enum HomeTemplateError {
    Provider(kube::Error),
    Unqualified,
}

impl PersistentHomeProvider {
    // formal: no decision — Retain the scoped clients and original provider identity.
    pub fn new(
        client: Client,
        namespace: String,
        controller: String,
        scope: HomeVolumeScope,
    ) -> Self {
        let resource = ApiResource::from_gvk_with_plural(
            &GroupVersionKind::gvk("snapshot.storage.k8s.io", "v1", "VolumeSnapshot"),
            "volumesnapshots",
        );
        Self {
            client: client.clone(),
            claims: Api::namespaced(client.clone(), &namespace),
            export_pods: Api::namespaced(client.clone(), &namespace),
            templates: Api::namespaced_with(client, &namespace, &resource),
            namespace,
            controller,
            scope,
        }
    }

    // formal: no decision — Borrow the original configured Kubernetes client.
    pub fn client(&self) -> &Client {
        &self.client
    }

    // formal: no decision — Borrow the original namespaced PVC client.
    pub fn claims(&self) -> &Api<PersistentVolumeClaim> {
        &self.claims
    }

    // formal: no decision — Borrow the original namespaced snapshot client.
    pub fn templates(&self) -> &Api<DynamicObject> {
        &self.templates
    }

    // formal: no decision — Borrow the original namespaced exporter Pod client.
    pub fn export_pods(&self) -> &Api<Pod> {
        &self.export_pods
    }

    // formal: no decision — Borrow the configured Kubernetes namespace.
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    // formal: no decision — Borrow the configured Home controller label.
    pub fn controller(&self) -> &str {
        &self.controller
    }

    // formal: no decision — Borrow the original frozen provider scope.
    pub fn scope(&self) -> &HomeVolumeScope {
        &self.scope
    }

    // formal: blocked — Read the original claim by name. | kube Api::get_opt | Use the stored namespace and preserve the actual optional claim or provider error. | provider::home_volumes::tests::verify_never_recreates_a_missing_or_replaced_recorded_home
    pub async fn read_claim(
        &self,
        reference: &str,
    ) -> Result<Option<PersistentVolumeClaim>, kube::Error> {
        self.claims.get_opt(reference).await
    }

    // formal: core — Fence the original provider DELETE by the observed version and exact UID. | provider::home_volume_store_policy::home_claim_release
    pub async fn release_claim(
        &self,
        claim: &PersistentVolumeClaim,
        reference: &str,
        uid: &str,
    ) -> Result<bool, HomeVolumeReleaseError> {
        match home_claim_release(
            claim.metadata.resource_version.as_deref(),
            claim.metadata.deletion_timestamp.is_some(),
        ) {
            HomeClaimRelease::MissingVersion => Err(HomeVolumeReleaseError::MissingVersion),
            HomeClaimRelease::Observe => Ok(false),
            HomeClaimRelease::Delete { version } => {
                let params = DeleteParams {
                    preconditions: Some(Preconditions {
                        uid: Some(uid.to_owned()),
                        resource_version: Some(version.to_owned()),
                    }),
                    ..DeleteParams::default()
                };
                match self.claims.delete(reference, &params).await {
                    Ok(_) => Ok(false),
                    Err(error) => {
                        let reason = match &error {
                            kube::Error::Api(response) => Some(response.reason.as_str()),
                            _ => None,
                        };
                        if export_delete_not_found(reason) {
                            Ok(true)
                        } else {
                            Err(HomeVolumeReleaseError::Provider(error))
                        }
                    }
                }
            }
        }
    }

    // formal: core — Read the exact named template and require every observed seed field. | provider::home_volume_store_policy::home_template_qualified
    pub async fn verify_template(
        &self,
        name: &str,
        generation: &str,
    ) -> Result<(), HomeTemplateError> {
        let template = self
            .templates
            .get(name)
            .await
            .map_err(HomeTemplateError::Provider)?;
        if !home_template_qualified(
            generation,
            template.metadata.uid.as_deref(),
            template.metadata.deletion_timestamp.is_some(),
            template
                .metadata
                .annotations
                .as_ref()
                .and_then(|annotations| annotations.get("cma/home-seed-format"))
                .map(String::as_str),
            template
                .data
                .pointer("/status/readyToUse")
                .and_then(serde_json::Value::as_bool),
        ) {
            return Err(HomeTemplateError::Unqualified);
        }
        Ok(())
    }
}
