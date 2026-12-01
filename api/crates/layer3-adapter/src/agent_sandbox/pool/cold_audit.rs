//! Read-only verification of collector attempts against a qualified Kubernetes audit export.
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

use super::{
    cold_audit_inventory::Inventory, cold_mutation::classify_response, cold_retirement::RETIRING,
    ColdPoolMutation, ColdPoolOperation, ColdPoolResponse, NativePoolBinding, API_GROUP,
    API_VERSION,
};
use crate::HomeVolumeScope;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColdPoolAuditEvidence {
    scope: HomeVolumeScope,
    // The operator supplies a qualified export with a shared API-server time and
    // resource-version domain for the listed routes.
    shared_observation_domain: bool,
    completions: Vec<Completion>,
    attempts: Vec<Readbacks>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Readbacks {
    audit_id: String,
    predecessor: Option<String>,
    named_absence: Option<String>,
    inventory: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Completion {
    #[serde(rename = "auditID")]
    audit_id: String,
    stage: String,
    verb: String,
    #[serde(rename = "requestURI")]
    request_uri: String,
    user: User,
    impersonated_user: Option<Value>,
    request_received_timestamp: String,
    stage_timestamp: String,
    response_status: Status,
    request_object: Option<Value>,
    response_object: Option<Value>,
}

#[derive(Deserialize)]
struct User {
    username: String,
}

#[derive(Deserialize)]
struct Status {
    code: u16,
}

#[derive(Debug, Serialize)]
pub struct ColdPoolAuditProof {
    pub response_status: u16,
    pub response_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    legacy_response_sha256: Option<String>,
    pub applied: bool,
    pub readback_audit_ids: Vec<String>,
}

impl ColdPoolAuditProof {
    fn from_response(
        receipt: ColdPoolResponse,
        body: &Value,
        applied: bool,
        readback_audit_ids: Vec<String>,
    ) -> Option<Self> {
        // Older journals hashed the parsed response in its original object order.
        let original_order = crate::provider_request_digest(body).ok()?;
        Some(Self {
            response_status: receipt.status,
            legacy_response_sha256: (original_order != receipt.body_sha256)
                .then_some(original_order),
            response_sha256: receipt.body_sha256,
            applied,
            readback_audit_ids,
        })
    }

    pub fn agrees_with_acknowledgement(
        &self,
        response: &ColdPoolResponse,
        operation: ColdPoolOperation,
    ) -> bool {
        self.applied
            && response.accepted(operation)
            && self.response_status == response.status
            && (self.response_sha256 == response.body_sha256
                || self.legacy_response_sha256.as_deref() == Some(response.body_sha256.as_str()))
    }
}

impl ColdPoolAuditEvidence {
    pub fn matches_scope(&self, scope: &HomeVolumeScope) -> bool {
        &self.scope == scope && self.shared_observation_domain
    }

    pub fn verify_attempt(
        &self,
        scope: &HomeVolumeScope,
        deployment: &str,
        principal: &str,
        binding: &NativePoolBinding,
        request: &ColdPoolMutation,
    ) -> Option<ColdPoolAuditProof> {
        if !self.matches_scope(scope) || principal.is_empty() || !request.valid_for(binding) {
            return None;
        }
        let completion = self.completion(&request.audit_id)?;
        let (verb, operation) = match request.operation {
            ColdPoolOperation::MarkerPatch => ("patch", request.operation),
            operation => ("delete", operation),
        };
        let status = completion.response_status.code;
        let response = completion.response_object.as_ref()?;
        if completion.user.username != principal
            || completion.impersonated_user.is_some()
            || completion.verb != verb
            || completion.path() != request.path
            || !completion.matches_body(request)
        {
            return None;
        }
        let receipt = classify_response(binding, request, status, true, response).ok()?;
        if !receipt.valid_for(request) {
            return None;
        }
        let (name, uid) = operation.name_uid(binding);
        if receipt.confirmed_rejection && named_status(response, operation, name, status) {
            return ColdPoolAuditProof::from_response(receipt, response, false, vec![]);
        }
        if !receipt.accepted(operation) {
            return None;
        }

        let mut matches = self
            .attempts
            .iter()
            .filter(|entry| entry.audit_id == request.audit_id);
        let readbacks = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let readback_audit_ids = match operation {
            ColdPoolOperation::MarkerPatch => {
                let predecessor = self.completion(readbacks.predecessor.as_deref()?)?;
                let object = predecessor.response_object.as_ref()?;
                (predecessor.is_get(&request.path, 200)
                    && predecessor.finished()? < completion.started()?
                    && object["apiVersion"] == API_VERSION
                    && object["kind"] == operation.kind()
                    && object["metadata"]["name"] == name
                    && object["metadata"]["namespace"] == request.namespace
                    && object["metadata"]["uid"] == uid
                    && object["metadata"]["resourceVersion"] == request.resource_version
                    && object["metadata"]["deletionTimestamp"].is_null()
                    && object["metadata"]["annotations"].get(RETIRING).is_none())
                .then(|| vec![predecessor.audit_id.clone()])?
            }
            _ => self.verify_foreground(deployment, binding, request, completion, readbacks)?,
        };
        ColdPoolAuditProof::from_response(receipt, response, true, readback_audit_ids)
    }

    fn completion(&self, audit_id: &str) -> Option<&Completion> {
        if !uuid::Uuid::parse_str(audit_id).is_ok_and(|id| id.to_string() == audit_id) {
            return None;
        }
        let mut found = self
            .completions
            .iter()
            .filter(|event| event.audit_id == audit_id && event.stage == "ResponseComplete");
        let event = found.next()?;
        (found.next().is_none() && event.started()? <= event.finished()?).then_some(event)
    }

    fn verify_foreground(
        &self,
        deployment: &str,
        binding: &NativePoolBinding,
        request: &ColdPoolMutation,
        deletion: &Completion,
        readbacks: &Readbacks,
    ) -> Option<Vec<String>> {
        let (name, _) = request.operation.name_uid(binding);
        let absence = self.completion(readbacks.named_absence.as_deref()?)?;
        if !absence.is_get(&request.path, 404)
            || absence.started()? <= deletion.finished()?
            || !named_status(
                absence.response_object.as_ref()?,
                request.operation,
                name,
                404,
            )
        {
            return None;
        }
        let (anchor_id, exact_ids) = readbacks.inventory.as_ref()?.split_first()?;
        let anchor = self.completion(anchor_id)?;
        let after_absence = absence.finished()?;
        if anchor.started()? <= after_absence || exact_ids.len() != Inventory::COUNT - 1 {
            return None;
        }
        let version = anchor.response_object.as_ref()?["metadata"]["resourceVersion"].as_str()?;
        if version.is_empty() || version == "0" {
            return None;
        }
        let mut inventory = Inventory::new(&request.namespace, version);
        let mut ids = BTreeSet::from([absence.audit_id.as_str(), anchor.audit_id.as_str()]);
        inventory.add(anchor.request_uri.as_str(), anchor.list()?, false)?;
        for id in exact_ids {
            let event = self.completion(id)?;
            if !ids.insert(id) || event.started()? <= anchor.finished()? {
                return None;
            }
            inventory.add(&event.request_uri, event.list()?, true)?;
        }
        inventory.verify(deployment, binding, request.operation)?;
        Some(ids.into_iter().map(str::to_owned).collect())
    }
}

impl Completion {
    fn path(&self) -> &str {
        self.request_uri
            .strip_suffix('?')
            .unwrap_or(&self.request_uri)
    }

    fn started(&self) -> Option<OffsetDateTime> {
        OffsetDateTime::parse(&self.request_received_timestamp, &Rfc3339).ok()
    }

    fn finished(&self) -> Option<OffsetDateTime> {
        OffsetDateTime::parse(&self.stage_timestamp, &Rfc3339).ok()
    }

    fn is_get(&self, path: &str, status: u16) -> bool {
        self.verb == "get" && self.path() == path && self.response_status.code == status
    }

    fn matches_body(&self, request: &ColdPoolMutation) -> bool {
        let Some(body) = &self.request_object else {
            return false;
        };
        if body == &request.body {
            return true;
        }
        if request.operation == ColdPoolOperation::MarkerPatch
            || body["apiVersion"] != "meta.k8s.io/__internal"
            || body["kind"] != "DeleteOptions"
        {
            return false;
        }
        // The API server logs the decoded DeleteOptions with internal TypeMeta.
        let mut decoded = body.clone();
        let Some(fields) = decoded.as_object_mut() else {
            return false;
        };
        fields.remove("apiVersion");
        fields.remove("kind");
        decoded == request.body
    }

    fn list(&self) -> Option<&Value> {
        (self.verb == "list" && self.response_status.code == 200)
            .then_some(self.response_object.as_ref()?)
    }
}

fn named_status(body: &Value, operation: ColdPoolOperation, name: &str, status: u16) -> bool {
    let reason = match status {
        404 => "NotFound",
        409 => "Conflict",
        _ => return false,
    };
    body["apiVersion"] == "v1"
        && body["kind"] == "Status"
        && body["status"] == "Failure"
        && body["code"] == status
        && body["reason"] == reason
        && body["details"]["group"] == API_GROUP
        && body["details"]["kind"] == operation.resource()
        && body["details"]["name"] == name
}

#[cfg(test)]
#[path = "cold_audit_tests.rs"]
mod tests;
