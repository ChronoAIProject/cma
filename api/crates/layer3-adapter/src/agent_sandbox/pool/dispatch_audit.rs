use std::sync::Arc;

use http::{HeaderValue, Method, Request};
use kube::{
    api::{DynamicObject, ListParams, ObjectMeta, Patch, PatchParams, PostParams},
    core::TypeMeta,
    Api, ResourceExt,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::{
    super::{allocation_dispatch, api_error},
    admission::DispatchOutcome,
    model, rejected, NativePoolAdmissionFence, Result, API_VERSION, OWNER_LABEL,
};

pub const DISPATCH_MARKER_ANNOTATION: &str = "cma/native-dispatch-marker";

fn dispatch_id(permit: &str, action: &str, sequence: i64) -> String {
    // Audit-ID requires UUID syntax. The permit already scopes this sequence
    // to one admitted dispatch generation.
    let name = format!("cma-native-pool-dispatch:{action}:{sequence}:{permit}");
    Uuid::new_v5(&Uuid::NAMESPACE_OID, name.as_bytes()).to_string()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativePoolAuditMode {
    Audit,
    Marker,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct NativePoolDispatchMarker {
    pub id: String,
    pub checkpoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch_identity: Option<ObjectMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch_spec: Option<Value>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct NativePoolAuditRequest {
    pub sequence: i64,
    pub audit_id: String,
    pub method: String,
    pub path: String,
    pub name: String,
    pub request_digest: String,
    pub receiver_uid: Option<String>,
    pub receiver_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker: Option<NativePoolDispatchMarker>,
}

/// Checks both evidence projections against the live adapter’s expected resource.
pub fn verify_native_pool_dispatch_result(
    kind: &str,
    entry: &NativePoolAuditRequest,
    request: &Value,
    response: &Value,
    watched: &Value,
) -> bool {
    let (Ok(mut desired), Ok(response), Ok(watched)) = (
        serde_json::from_value::<DynamicObject>(request.clone()),
        serde_json::from_value::<DynamicObject>(response.clone()),
        serde_json::from_value::<DynamicObject>(watched.clone()),
    ) else {
        return false;
    };
    let types = TypeMeta {
        api_version: API_VERSION.into(),
        kind: kind.into(),
    };
    let patch = entry.method == "PATCH";
    if patch {
        let Some((expected, spec)) = entry.marker.as_ref().and_then(|marker| {
            marker
                .patch_identity
                .as_ref()
                .zip(marker.patch_spec.as_ref())
        }) else {
            return false;
        };
        if spec.get("replicas").and_then(Value::as_u64).is_none()
            || spec
                .pointer("/sandboxTemplateRef/name")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
            || spec
                .pointer("/updateStrategy/type")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
        {
            return false;
        }
        desired.data["spec"] = spec.clone();
        let annotations = desired.metadata.annotations.take().unwrap_or_default();
        desired.metadata = expected.clone();
        desired
            .metadata
            .annotations
            .get_or_insert_default()
            .extend(annotations);
        desired.types = Some(types.clone());
    }
    desired.types.as_ref() == Some(&types)
        && desired
            .labels()
            .get(OWNER_LABEL)
            .is_some_and(|deployment| !deployment.is_empty())
        && model::verify_identity(&response, &desired).is_ok()
        && model::verify_identity(&watched, &desired).is_ok()
        && (!patch
            || (model::verify_spec(&response, &desired).is_ok()
                && model::verify_spec(&watched, &desired).is_ok()))
}

pub(super) struct DispatchAudit {
    admission: Arc<dyn NativePoolAdmissionFence>,
    permit: String,
    writer: String,
    sequence: i64,
    store_failed: bool,
    mode: NativePoolAuditMode,
}

impl DispatchAudit {
    pub(super) fn new(
        admission: Arc<dyn NativePoolAdmissionFence>,
        permit: &str,
        mode: NativePoolAuditMode,
    ) -> Self {
        Self {
            admission,
            permit: permit.into(),
            writer: dispatch_id(permit, "writer", 0),
            sequence: 0,
            store_failed: false,
            mode,
        }
    }

    async fn send(
        &mut self,
        api: &Api<DynamicObject>,
        name: &str,
        mut request: Request<Vec<u8>>,
        desired_patch: Option<&DynamicObject>,
    ) -> Result<kube::Result<DynamicObject>> {
        let mut body: Value = serde_json::from_slice(request.body())
            .map_err(|_| rejected("native pool audit request body is invalid"))?;
        let sequence = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| rejected("native pool dispatch sequence exhausted"))?;
        let marker = if self.mode == NativePoolAuditMode::Marker {
            let id = dispatch_id(&self.permit, "marker", sequence);
            let mut marker = mark_dispatch(api, name, request.method(), &mut body, id).await?;
            if let Some(desired) = desired_patch {
                marker.patch_identity = Some(desired.metadata.clone());
                marker.patch_spec = desired.data.get("spec").cloned();
            }
            Some(marker)
        } else {
            None
        };
        body.sort_all_objects();
        if marker.is_some() {
            *request.body_mut() = serde_json::to_vec(&body)
                .map_err(|_| rejected("marked native pool request cannot be encoded"))?;
        }
        let descriptor = NativePoolAuditRequest {
            sequence,
            audit_id: dispatch_id(&self.permit, "audit", sequence),
            method: request.method().to_string(),
            path: request.uri().path().into(),
            name: name.into(),
            request_digest: crate::provider_request_digest(&body)?,
            receiver_uid: body
                .pointer("/metadata/uid")
                .and_then(Value::as_str)
                .map(str::to_owned),
            receiver_version: body
                .pointer("/metadata/resourceVersion")
                .and_then(Value::as_str)
                .map(str::to_owned),
            marker,
        };
        request.headers_mut().insert(
            "audit-id",
            HeaderValue::from_str(&descriptor.audit_id)
                .map_err(|_| rejected("native pool audit ID is invalid"))?,
        );
        let appended = self
            .admission
            .append_dispatch_audit(&self.permit, &self.writer, &descriptor)
            .await;
        self.observe_store(appended)?;
        self.sequence = descriptor.sequence;
        let response = api.clone().into_client().request(request).await;
        let finished = self
            .admission
            .finish_dispatch_send(
                &self.permit,
                &self.writer,
                &descriptor.audit_id,
                descriptor.sequence,
            )
            .await;
        self.observe_store(finished)?;
        Ok(response)
    }

    fn observe_store(&mut self, result: Result<()>) -> Result<()> {
        if result.is_err() {
            self.store_failed = true;
        }
        result
    }
}

async fn mark_dispatch(
    api: &Api<DynamicObject>,
    name: &str,
    method: &Method,
    body: &mut Value,
    id: String,
) -> Result<NativePoolDispatchMarker> {
    let checkpoint = if *method == Method::PATCH {
        body.pointer("/metadata/resourceVersion")
            .and_then(Value::as_str)
            .map(str::to_owned)
    } else {
        let select = ListParams::default()
            .fields(&format!("metadata.name={name}"))
            .limit(1);
        api.list(&select)
            .await
            .map_err(api_error)?
            .metadata
            .resource_version
    };
    let checkpoint = checkpoint
        .filter(|value| !value.is_empty() && value != "0")
        .ok_or_else(|| rejected("native pool dispatch checkpoint is missing"))?;
    let metadata = body
        .get_mut("metadata")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| rejected("native pool request metadata is missing"))?;
    let annotations = metadata
        .entry("annotations")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .ok_or_else(|| rejected("native pool request annotations are invalid"))?;
    if annotations
        .insert(DISPATCH_MARKER_ANNOTATION.into(), Value::String(id.clone()))
        .is_some()
    {
        return Err(rejected(
            "native pool request already has a dispatch marker",
        ));
    }
    Ok(NativePoolDispatchMarker {
        id,
        checkpoint,
        patch_identity: None,
        patch_spec: None,
    })
}

impl DispatchOutcome {
    pub(super) async fn create(
        &mut self,
        api: &Api<DynamicObject>,
        desired: &DynamicObject,
    ) -> Result<kube::Result<DynamicObject>> {
        self.create_with_replay_policy(api, desired, false).await
    }

    pub(super) async fn create_once(
        &mut self,
        api: &Api<DynamicObject>,
        desired: &DynamicObject,
    ) -> Result<kube::Result<DynamicObject>> {
        self.create_with_replay_policy(api, desired, true).await
    }

    async fn create_with_replay_policy(
        &mut self,
        api: &Api<DynamicObject>,
        desired: &DynamicObject,
        single_send: bool,
    ) -> Result<kube::Result<DynamicObject>> {
        let params = PostParams::default();
        let response = if let Some(audit) = self.audit.as_mut() {
            let bytes = serde_json::to_vec(desired)
                .map_err(|_| rejected("native pool create cannot be encoded"))?;
            let mut request = kube::core::Request::new(api.resource_url())
                .create(&params, bytes)
                .map_err(|_| rejected("native pool create cannot be built"))?;
            request.extensions_mut().insert("create");
            if single_send {
                request
                    .extensions_mut()
                    .insert(allocation_dispatch::SingleCreateDispatch);
            }
            audit.send(api, &desired.name_any(), request, None).await
        } else if single_send {
            allocation_dispatch::send_once(api, desired).await
        } else {
            Ok(api.create(&params, desired).await)
        };
        self.observe_response(response)
    }

    pub(super) async fn patch(
        &mut self,
        api: &Api<DynamicObject>,
        desired: &DynamicObject,
        patch: Value,
    ) -> Result<kube::Result<DynamicObject>> {
        let name = desired.name_any();
        let params = PatchParams::default();
        let patch = Patch::Merge(patch);
        let response = if let Some(audit) = self.audit.as_mut() {
            let mut request = kube::core::Request::new(api.resource_url())
                .patch(&name, &params, &patch)
                .map_err(|_| rejected("native pool patch cannot be built"))?;
            request.extensions_mut().insert("patch");
            audit.send(api, &name, request, Some(desired)).await
        } else {
            Ok(api.patch(&name, &params, &patch).await)
        };
        self.observe_response(response)
    }

    fn observe_response(
        &mut self,
        response: Result<kube::Result<DynamicObject>>,
    ) -> Result<kube::Result<DynamicObject>> {
        match &response {
            Ok(response) => self.observe_write(response),
            Err(_) => self.uncertain = true,
        }
        response
    }

    pub(super) async fn seal_audit(&self) -> Result<()> {
        if let Some(audit) = &self.audit {
            if audit.sequence > 0 && !audit.store_failed {
                audit
                    .admission
                    .seal_dispatch_audit(&audit.permit, &audit.writer, audit.sequence)
                    .await?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatch_id_preserves_the_permit_sequence_and_action() {
        let id = dispatch_id("permit-fence-1", "audit", 1);
        Uuid::parse_str(&id).unwrap();
        assert_eq!(id, dispatch_id("permit-fence-1", "audit", 1));
        assert_ne!(id, dispatch_id("permit-fence-2", "audit", 1));
        assert_ne!(id, dispatch_id("permit-fence-1", "audit", 2));
        assert_ne!(id, dispatch_id("permit-fence-1", "marker", 1));
    }
}
