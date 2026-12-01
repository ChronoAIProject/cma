//! Exact single-send requests for cold retirement and their provider acknowledgements.
use http::{header::CONTENT_TYPE, HeaderValue, Request};
use kube::{api::DynamicObject, client::Body, Api};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::{rejected, ColdPoolMutationGuard, NativePoolBinding, Result, API_VERSION};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ColdPoolOperation {
    MarkerPatch,
    PoolDelete,
    TemplateDelete,
}

impl ColdPoolOperation {
    pub fn method(self) -> &'static str {
        match self {
            Self::MarkerPatch => "PATCH",
            Self::PoolDelete | Self::TemplateDelete => "DELETE",
        }
    }

    pub(super) fn resource(self) -> &'static str {
        match self {
            Self::MarkerPatch | Self::PoolDelete => super::POOL_RESOURCE,
            Self::TemplateDelete => super::TEMPLATE_RESOURCE,
        }
    }

    pub(super) fn kind(self) -> &'static str {
        match self {
            Self::MarkerPatch | Self::PoolDelete => "SandboxWarmPool",
            Self::TemplateDelete => "SandboxTemplate",
        }
    }

    pub fn name_uid(self, binding: &NativePoolBinding) -> (&str, &str) {
        match self {
            Self::MarkerPatch | Self::PoolDelete => (&binding.name, &binding.uid),
            Self::TemplateDelete => (&binding.template_name, &binding.template_uid),
        }
    }

    fn body(self, uid: &str, rv: &str) -> Value {
        match self {
            Self::MarkerPatch => json!({"metadata": {
                "uid": uid, "resourceVersion": rv,
                "annotations": {super::cold_retirement::RETIRING: "true"},
            }}),
            Self::PoolDelete | Self::TemplateDelete => json!({
                "propagationPolicy": "Foreground", "preconditions": {
                    "uid": uid, "resourceVersion": rv,
                }
            }),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ColdPoolMutation {
    pub audit_id: String,
    pub operation: ColdPoolOperation,
    pub namespace: String,
    pub path: String,
    pub resource_version: String,
    pub body: Value,
}

impl ColdPoolMutation {
    pub fn from_dispatch_key(
        binding: &NativePoolBinding,
        operation: ColdPoolOperation,
        namespace: &str,
        resource_version: &str,
        dispatch_key: &str,
    ) -> Result<Self> {
        let (name, uid) = operation.name_uid(binding);
        let request = Self {
            audit_id: audit_id(dispatch_key)?,
            operation,
            namespace: namespace.into(),
            path: format!(
                "/apis/{API_VERSION}/namespaces/{namespace}/{}/{name}",
                operation.resource()
            ),
            resource_version: resource_version.into(),
            body: operation.body(uid, resource_version),
        };
        if !request.valid_for(binding) {
            return Err(rejected("cold pool request identity is invalid"));
        }
        Ok(request)
    }

    pub fn valid_for(&self, binding: &NativePoolBinding) -> bool {
        let (name, uid) = self.operation.name_uid(binding);
        let namespace = &self.namespace;
        Uuid::parse_str(&self.audit_id).is_ok_and(|id| id.to_string() == self.audit_id)
            && !namespace.is_empty()
            && namespace
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !uid.is_empty()
            && !self.resource_version.is_empty()
            && self.resource_version != "0"
            && self.resource_version.len() <= 128
            && self.path
                == format!(
                    "/apis/{API_VERSION}/namespaces/{namespace}/{}/{name}",
                    self.operation.resource()
                )
            && self.body == self.operation.body(uid, &self.resource_version)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ColdPoolResponse {
    pub status: u16,
    pub body_sha256: String,
    pub audit_id_matched: bool,
    pub confirmed_rejection: bool,
    pub delete_acknowledged: bool,
    pub marker_resource_version: Option<String>,
}

impl ColdPoolResponse {
    pub fn valid_for(&self, mutation: &ColdPoolMutation) -> bool {
        (100..600).contains(&self.status)
            && crate::provider_finality::digest(&self.body_sha256)
            && (!self.confirmed_rejection
                || (self.audit_id_matched && matches!(self.status, 404 | 409)))
            && (!self.delete_acknowledged
                || (mutation.operation != ColdPoolOperation::MarkerPatch
                    && matches!(self.status, 200 | 202)))
            && self.marker_resource_version.as_ref().is_none_or(|version| {
                mutation.operation == ColdPoolOperation::MarkerPatch
                    && self.status == 200
                    && !version.is_empty()
                    && version != "0"
                    && version != &mutation.resource_version
                    && version.len() <= 128
            })
    }

    pub fn accepted(&self, operation: ColdPoolOperation) -> bool {
        self.audit_id_matched
            && match operation {
                ColdPoolOperation::MarkerPatch => {
                    self.status == 200 && self.marker_resource_version.is_some()
                }
                ColdPoolOperation::PoolDelete | ColdPoolOperation::TemplateDelete => {
                    matches!(self.status, 200 | 202) && self.delete_acknowledged
                }
            }
    }
}

pub(super) async fn send(
    api: &Api<DynamicObject>,
    guard: &dyn ColdPoolMutationGuard,
    binding: &NativePoolBinding,
    operation: ColdPoolOperation,
    namespace: &str,
    resource_version: &str,
    dispatch_key: &str,
) -> Result<bool> {
    let mutation = ColdPoolMutation::from_dispatch_key(
        binding,
        operation,
        namespace,
        resource_version,
        dispatch_key,
    )?;
    let (name, _) = operation.name_uid(binding);
    if mutation.path != format!("{}/{name}", api.resource_url()) {
        return Err(rejected(
            "cold pool request is bound to another provider API",
        ));
    }
    let content_type = match operation {
        ColdPoolOperation::MarkerPatch => "application/merge-patch+json",
        _ => "application/json",
    };
    let bytes = serde_json::to_vec(&mutation.body)
        .map_err(|_| rejected("cold pool request cannot be encoded"))?;
    let request = Request::builder()
        .method(operation.method())
        .uri(&mutation.path)
        .header(CONTENT_TYPE, content_type)
        .header(
            "audit-id",
            HeaderValue::from_str(&mutation.audit_id)
                .map_err(|_| rejected("cold pool Audit-ID is invalid"))?,
        )
        .body(Body::from(bytes))
        .map_err(|_| rejected("cold pool request cannot be built"))?;
    let response = api
        .clone()
        .into_client()
        .send(request)
        .await
        .map_err(super::super::api_error)?;
    let status = response.status().as_u16();
    let audit_id_matched = response
        .headers()
        .get("audit-id")
        .is_some_and(|value| value.as_bytes() == mutation.audit_id.as_bytes());
    let body = response
        .into_body()
        .collect_bytes()
        .await
        .map_err(super::super::api_error)?;
    let body: Value = serde_json::from_slice(&body)
        .map_err(|_| rejected("cold pool response cannot be decoded"))?;
    let receipt = classify_response(binding, &mutation, status, audit_id_matched, &body)?;
    let accepted = guard.observe(binding, &mutation, receipt).await?;
    if !(200..300).contains(&status) {
        let error = serde_json::from_value(body)
            .map(kube::Error::Api)
            .map_err(|_| rejected("cold pool received an invalid Kubernetes error response"))?;
        return Err(super::super::api_error(error));
    }
    Ok(accepted)
}

fn audit_id(dispatch_key: &str) -> Result<String> {
    if !crate::provider_finality::digest(dispatch_key) {
        return Err(rejected(
            "cold pool mutation requires its admitted dispatch key",
        ));
    }
    // The provider requires UUID syntax. Re-encode the recorded action key
    // while the request carries the exact provider UID and resource version.
    let name = format!("cma-cold-pool-dispatch:{dispatch_key}");
    Ok(Uuid::new_v5(&Uuid::NAMESPACE_OID, name.as_bytes()).to_string())
}

pub(super) fn classify_response(
    binding: &NativePoolBinding,
    mutation: &ColdPoolMutation,
    status: u16,
    audit_id_matched: bool,
    body: &Value,
) -> Result<ColdPoolResponse> {
    let operation = mutation.operation;
    let (name, uid) = operation.name_uid(binding);
    let namespace = mutation.namespace.as_str();
    let confirmed_rejection = audit_id_matched
        && body["kind"] == "Status"
        && body["status"] == "Failure"
        && body["code"] == status
        && matches!(
            (status, body["reason"].as_str()),
            (409, Some("Conflict")) | (404, Some("NotFound"))
        );
    let same_object = body["kind"] == operation.kind()
        && body["apiVersion"] == API_VERSION
        && body["metadata"]["uid"] == uid
        && body["metadata"]["name"] == name
        && body["metadata"]["namespace"] == namespace;
    let delete_acknowledged = matches!(status, 200 | 202)
        && operation != ColdPoolOperation::MarkerPatch
        && ((same_object && body["metadata"]["deletionTimestamp"].is_string())
            || (body["kind"] == "Status"
                && body["status"] == "Success"
                && body["details"]["uid"]
                    .as_str()
                    .is_none_or(|value| value == uid)
                && body["details"]["name"]
                    .as_str()
                    .is_none_or(|value| value == name)));
    let marker_resource_version = (status == 200
        && operation == ColdPoolOperation::MarkerPatch
        && same_object
        && body["metadata"]["annotations"][super::cold_retirement::RETIRING] == "true")
        .then_some(&body["metadata"]["resourceVersion"])
        .and_then(Value::as_str)
        .filter(|version| {
            !version.is_empty() && *version != "0" && *version != mutation.resource_version
        })
        .map(str::to_owned);
    let mut canonical_body = body.clone();
    canonical_body.sort_all_objects();
    Ok(ColdPoolResponse {
        status,
        audit_id_matched,
        confirmed_rejection,
        delete_acknowledged,
        marker_resource_version,
        body_sha256: crate::provider_request_digest(&canonical_body)?,
    })
}

#[cfg(test)]
mod tests {
    use super::super::{
        fixture::{prefix, Fixture},
        home_tests::{adopted, assigned_spec, MEMBER, VOLUME},
        NativeHomeVolumes,
    };
    use crate::{HomeVolumeMode, HomeVolumeStore};

    fn admitted_spec() -> super::super::NativePoolSpec {
        let mut spec = super::super::tests::spec();
        spec.image.labels.insert(
            crate::RUNTIME_CONTRACT_LABEL.into(),
            crate::RUNTIME_CONTRACT_VERSION.into(),
        );
        spec
    }

    #[test]
    fn cold_pool_audit_id_preserves_the_admitted_key() {
        let first = "a".repeat(64);
        let next = "b".repeat(64);
        let audit = super::audit_id(&first).unwrap();
        assert_eq!(uuid::Uuid::parse_str(&audit).unwrap().to_string(), audit);
        assert_eq!(super::audit_id(&first).unwrap(), audit);
        assert_ne!(super::audit_id(&next).unwrap(), audit);
        assert!(super::audit_id("unadmitted").is_err());
    }

    #[tokio::test]
    async fn cold_pool_dispatch_keeps_original_uid_version_and_audit_id() {
        use super::{ColdPoolMutation, ColdPoolOperation};

        let fixture = Fixture::new().await;
        let claim = assigned_spec(&fixture, &admitted_spec()).await;
        let binding = &claim.request.pool;
        let request = ColdPoolMutation::from_dispatch_key(
            binding,
            ColdPoolOperation::PoolDelete,
            "cma-test",
            "17",
            &"b".repeat(64),
        )
        .unwrap();
        assert!(request.valid_for(binding));
        assert_eq!(request.body["preconditions"]["uid"], binding.uid);
        assert_eq!(request.body["preconditions"]["resourceVersion"], "17");
        assert_eq!(request.audit_id, super::audit_id(&"b".repeat(64)).unwrap());

        let mut replacement = binding.clone();
        replacement.uid = "replacement-uid".into();
        assert!(!request.valid_for(&replacement));
    }

    #[tokio::test]
    async fn v4_home_release_refuses_absence_for_a_replaced_allocation() {
        let fixture = Fixture::new().await;
        let mut spec = admitted_spec();
        spec.home.mode = HomeVolumeMode::NativeVctEmptyV1;
        spec.home.template_name.clear();
        spec.home.template_generation.clear();
        let claim = assigned_spec(&fixture, &spec).await;
        let home = adopted(&fixture, &claim).await;
        let store = NativeHomeVolumes::new(
            fixture.kubernetes.clone(),
            fixture.client.config.clone(),
            "fixture",
        )
        .unwrap();

        let before = {
            let mut state = fixture.state.lock().unwrap();
            let mut replacement = state.rows.remove(MEMBER).unwrap();
            assert_eq!(replacement["metadata"]["uid"], "member-uid");
            replacement["metadata"]["uid"] = serde_json::json!("replacement-uid");
            state.rows.insert(MEMBER.into(), replacement);
            state
                .rows
                .remove(&format!("{}/sandboxclaims/{}", prefix(), claim.name))
                .unwrap();
            state.rows.remove(VOLUME).unwrap();
            state.calls.len()
        };
        for _ in 0..2 {
            assert!(matches!(
                store.observe_native_home_finality(&home).await,
                Err(crate::AdapterError::Unavailable(_))
            ));
        }
        fixture.state.lock().unwrap().rows.remove(MEMBER).unwrap();
        let proof = store.observe_native_home_finality(&home).await.unwrap();
        assert_eq!(proof.home(), &home);
        let origin = proof.home().receipt.native_authority.as_deref().unwrap();
        assert_eq!(origin.sandbox_uid, "member-uid");
        assert_eq!(origin.claim.uid, claim.uid);
        assert_eq!(origin.pvc_uid, "pvc-uid");
        assert!(fixture.state.lock().unwrap().calls[before..]
            .iter()
            .all(|(request, _)| request.starts_with("GET ")));
    }
}
