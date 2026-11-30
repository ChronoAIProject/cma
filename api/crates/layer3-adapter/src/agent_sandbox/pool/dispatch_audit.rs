use std::sync::Arc;

use http::{HeaderValue, Request};
use kube::{
    api::{DynamicObject, Patch, PatchParams, PostParams},
    Api, ResourceExt,
};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use super::{admission::DispatchOutcome, rejected, NativePoolAdmissionFence, Result};

#[derive(Debug, Serialize)]
pub struct NativePoolAuditRequest {
    pub sequence: i64,
    pub audit_id: String,
    pub method: String,
    pub path: String,
    pub name: String,
    pub request_digest: String,
    pub receiver_uid: Option<String>,
    pub receiver_version: Option<String>,
}

pub(super) struct DispatchAudit {
    admission: Arc<dyn NativePoolAdmissionFence>,
    permit: String,
    writer: String,
    sequence: i64,
    store_failed: bool,
}

impl DispatchAudit {
    pub(super) fn new(admission: Arc<dyn NativePoolAdmissionFence>, permit: &str) -> Self {
        Self {
            admission,
            permit: permit.into(),
            writer: Uuid::new_v4().to_string(),
            sequence: 0,
            store_failed: false,
        }
    }

    async fn send(
        &mut self,
        api: &Api<DynamicObject>,
        name: &str,
        mut request: Request<Vec<u8>>,
    ) -> Result<kube::Result<DynamicObject>> {
        let mut body: Value = serde_json::from_slice(request.body())
            .map_err(|_| rejected("native pool audit request body is invalid"))?;
        body.sort_all_objects();
        let descriptor = NativePoolAuditRequest {
            sequence: self.sequence + 1,
            audit_id: Uuid::new_v4().to_string(),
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

impl DispatchOutcome {
    pub(super) async fn create(
        &mut self,
        api: &Api<DynamicObject>,
        desired: &DynamicObject,
    ) -> Result<kube::Result<DynamicObject>> {
        let params = PostParams::default();
        let response = if let Some(audit) = self.audit.as_mut() {
            let bytes = serde_json::to_vec(desired)
                .map_err(|_| rejected("native pool create cannot be encoded"))?;
            let mut request = kube::core::Request::new(api.resource_url())
                .create(&params, bytes)
                .map_err(|_| rejected("native pool create cannot be built"))?;
            request.extensions_mut().insert("create");
            audit.send(api, &desired.name_any(), request).await
        } else {
            Ok(api.create(&params, desired).await)
        };
        self.observe_response(response)
    }

    pub(super) async fn patch(
        &mut self,
        api: &Api<DynamicObject>,
        name: &str,
        patch: Value,
    ) -> Result<kube::Result<DynamicObject>> {
        let params = PatchParams::default();
        let patch = Patch::Merge(patch);
        let response = if let Some(audit) = self.audit.as_mut() {
            let mut request = kube::core::Request::new(api.resource_url())
                .patch(name, &params, &patch)
                .map_err(|_| rejected("native pool patch cannot be built"))?;
            request.extensions_mut().insert("patch");
            audit.send(api, name, request).await
        } else {
            Ok(api.patch(name, &params, &patch).await)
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
