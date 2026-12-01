//! Offline join of a sealed permit export with qualified Kubernetes evidence.

use layer3_adapter::{
    agent_sandbox::{
        verify_native_pool_dispatch_result, NativePoolAuditRequest, DISPATCH_MARKER_ANNOTATION,
    },
    HomeVolumeScope,
};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashSet, fs::File, io::Read};

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const PROVIDER_PATH: &str = "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/";
pub(crate) const COMMAND: &str = "--verify-native-dispatch-evidence";

#[derive(Deserialize)]
struct Evidence {
    state: String,
    dispatch_audit: Journal,
    completions: Vec<Completion>,
    watches: Vec<Watch>,
    #[serde(default)]
    template_snapshots: Vec<TemplateSnapshot>,
}

#[derive(Deserialize)]
struct Journal {
    version: i64,
    sealed: bool,
    sequence: i64,
    scope: HomeVolumeScope,
    principal: String,
    pending: Option<Value>,
    requests: Vec<NativePoolAuditRequest>,
}

#[derive(Deserialize)]
struct Completion {
    scope: HomeVolumeScope,
    #[serde(rename = "auditID")]
    audit_id: String,
    stage: String,
    user: User,
    verb: String,
    #[serde(rename = "requestURI")]
    request_uri: String,
    #[serde(rename = "requestObject")]
    request: Value,
    #[serde(rename = "responseStatus")]
    result: Status,
    #[serde(rename = "responseObject")]
    response: Value,
}

#[derive(Deserialize)]
struct User {
    username: String,
}

#[derive(Deserialize)]
struct Status {
    code: u16,
}

// Continuity is attested by the qualified watch exporter. Its input is the
// full per-object watch from the given checkpoint, with no relist on gaps.
#[derive(Deserialize)]
struct Watch {
    audit_id: String,
    scope: HomeVolumeScope,
    path: String,
    name: String,
    checkpoint: String,
    continuous: bool,
    events: Vec<Event>,
}

#[derive(Deserialize)]
struct Event {
    #[serde(rename = "type")]
    kind: String,
    object: Value,
}

// The qualified exporter attests that the pool and template share one
// resource-version domain and preserves both the exact LIST request and response.
#[derive(Deserialize)]
struct TemplateSnapshot {
    audit_id: String,
    scope: HomeVolumeScope,
    path: String,
    name: String,
    requested_version: String,
    resource_version_match: String,
    shared_resource_version_domain: bool,
    list: TemplateList,
}

#[derive(Deserialize)]
struct TemplateList {
    #[serde(rename = "apiVersion")]
    api_version: String,
    kind: String,
    metadata: TemplateListMetadata,
    items: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TemplateListMetadata {
    resource_version: String,
    #[serde(rename = "continue")]
    continuation: Option<String>,
}

pub(crate) fn command(arguments: &[String]) -> Result<usize, &'static str> {
    let [_, path] = arguments else {
        return Err("usage: cma --verify-native-dispatch-evidence PRIVATE_INPUT");
    };
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|_| "native dispatch evidence is unreadable")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("native dispatch evidence exceeds the size limit");
    }
    verify(&bytes)
}

fn verify(bytes: &[u8]) -> Result<usize, &'static str> {
    let evidence: Evidence = serde_json::from_slice(bytes)
        .map_err(|_| "native dispatch permit held: invalid evidence")?;
    evidence.verify()
}

impl Evidence {
    fn verify(&self) -> Result<usize, &'static str> {
        let journal = &self.dispatch_audit;
        let count = journal.requests.len();
        let resize_count = journal
            .requests
            .iter()
            .filter(|request| request.method == "PATCH")
            .count();
        if self.state != "dispatched"
            || journal.version != 1
            || !journal.sealed
            || journal.pending.is_some()
            || count == 0
            || usize::try_from(journal.sequence).ok() != Some(count)
            || self.completions.len() != count
            || self.watches.len() != count
        {
            return Err("native dispatch permit held: incomplete sealed history");
        }
        if self.template_snapshots.len() != resize_count {
            return Err("native dispatch permit held: incomplete template history");
        }
        let mut audit_ids = HashSet::new();
        let mut markers = HashSet::new();
        for (index, request) in journal.requests.iter().enumerate() {
            if usize::try_from(request.sequence).ok() != Some(index + 1)
                || uuid::Uuid::parse_str(&request.audit_id).is_err()
                || !audit_ids.insert(&request.audit_id)
                || !request.marker.as_ref().is_some_and(|marker| {
                    uuid::Uuid::parse_str(&marker.id).is_ok() && markers.insert(&marker.id)
                })
            {
                return Err("native dispatch permit held: ambiguous request history");
            }
            let mut completions = self
                .completions
                .iter()
                .filter(|entry| entry.audit_id == request.audit_id);
            let mut watches = self
                .watches
                .iter()
                .filter(|entry| entry.audit_id == request.audit_id);
            let (Some(completion), None, Some(watch), None) = (
                completions.next(),
                completions.next(),
                watches.next(),
                watches.next(),
            ) else {
                return Err("native dispatch permit held: missing or duplicate observation");
            };
            if !matches_request(journal, request, completion, watch) {
                return Err("native dispatch permit held: original write is unproved");
            }
            if request.method == "PATCH" && !self.matches_template_at_resize(request, completion) {
                return Err("native dispatch permit held: template UID at resize is unproved");
            }
        }
        Ok(count)
    }

    fn matches_template_at_resize(
        &self,
        request: &NativePoolAuditRequest,
        completion: &Completion,
    ) -> bool {
        let mut snapshots = self
            .template_snapshots
            .iter()
            .filter(|snapshot| snapshot.audit_id == request.audit_id);
        let (Some(snapshot), None, Some((_, committed_version))) = (
            snapshots.next(),
            snapshots.next(),
            identity(&completion.response),
        ) else {
            return false;
        };
        snapshot.matches(&self.dispatch_audit.scope, request, committed_version)
    }
}

impl TemplateSnapshot {
    fn matches(
        &self,
        scope: &HomeVolumeScope,
        request: &NativePoolAuditRequest,
        committed_version: &str,
    ) -> bool {
        let Some((pool, spec)) = request.marker.as_ref().and_then(|marker| {
            marker
                .patch_identity
                .as_ref()
                .zip(marker.patch_spec.as_ref())
        }) else {
            return false;
        };
        let (Some(namespace), Some(name), Some(expected_uid), [template]) = (
            pool.namespace.as_deref(),
            spec.pointer("/sandboxTemplateRef/name")
                .and_then(Value::as_str),
            pool.annotations
                .as_ref()
                .and_then(|annotations| annotations.get("cma/pool-template-uid")),
            self.list.items.as_slice(),
        ) else {
            return false;
        };
        self.scope == *scope
            && self.shared_resource_version_domain
            && self.path == format!("{PROVIDER_PATH}{namespace}/sandboxtemplates")
            && self.name == name
            && self.resource_version_match == "Exact"
            && self.requested_version == committed_version
            && self.list.metadata.resource_version == committed_version
            && self
                .list
                .metadata
                .continuation
                .as_deref()
                .is_none_or(str::is_empty)
            && self.list.api_version == "extensions.agents.x-k8s.io/v1beta1"
            && self.list.kind == "SandboxTemplateList"
            && template.get("apiVersion").and_then(Value::as_str)
                == Some(self.list.api_version.as_str())
            && template.get("kind").and_then(Value::as_str) == Some("SandboxTemplate")
            && template.pointer("/metadata/name").and_then(Value::as_str) == Some(name)
            && template
                .pointer("/metadata/namespace")
                .and_then(Value::as_str)
                == Some(namespace)
            && template
                .pointer("/metadata/deletionTimestamp")
                .is_none_or(Value::is_null)
            && identity(template).is_some_and(|(uid, _)| uid == expected_uid)
    }
}

fn matches_request(
    journal: &Journal,
    request: &NativePoolAuditRequest,
    completion: &Completion,
    watch: &Watch,
) -> bool {
    let Some(marker) = &request.marker else {
        return false;
    };
    let Some((namespace, resource_path)) = request
        .path
        .strip_prefix(PROVIDER_PATH)
        .and_then(|path| path.split_once('/'))
    else {
        return false;
    };
    let (resource, object_name) = resource_path
        .split_once('/')
        .map_or((resource_path, None), |(resource, name)| {
            (resource, Some(name))
        });
    let collection = format!("{PROVIDER_PATH}{namespace}/{resource}");
    let kind = match resource {
        "sandboxclaims" => "SandboxClaim",
        "sandboxwarmpools" => "SandboxWarmPool",
        "sandboxtemplates" => "SandboxTemplate",
        _ => return false,
    };
    let (verb, code, event_kind) = match (request.method.as_str(), object_name) {
        ("POST", None) if request.receiver_version.is_none() && request.receiver_uid.is_none() => {
            ("create", 201, "ADDED")
        }
        ("PATCH", Some(name))
            if resource == "sandboxwarmpools"
                && name == request.name
                && request.receiver_version.as_deref() == Some(marker.checkpoint.as_str())
                && request
                    .receiver_uid
                    .as_deref()
                    .is_some_and(|uid| !uid.is_empty()) =>
        {
            ("patch", 200, "MODIFIED")
        }
        _ => return false,
    };
    if namespace.is_empty()
        || request.name.is_empty()
        || completion.scope != journal.scope
        || watch.scope != journal.scope
        || journal.principal.is_empty()
        || completion.user.username != journal.principal
        || completion.stage != "ResponseComplete"
        || completion.verb != verb
        || completion.request_uri.trim_end_matches('?') != request.path
        || completion.result.code != code
        || watch.path != collection
        || watch.name != request.name
        || !watch.continuous
        || watch.checkpoint != marker.checkpoint
        || watch.checkpoint.is_empty()
        || watch.checkpoint == "0"
        || annotation(&completion.request) != Some(marker.id.as_str())
    {
        return false;
    }
    let mut canonical = completion.request.clone();
    canonical.sort_all_objects();
    if !layer3_adapter::provider_request_digest(&canonical)
        .is_ok_and(|digest| digest == request.request_digest)
    {
        return false;
    }
    if verb == "patch"
        && (completion
            .request
            .pointer("/metadata/uid")
            .and_then(Value::as_str)
            != request.receiver_uid.as_deref()
            || completion
                .request
                .pointer("/metadata/resourceVersion")
                .and_then(Value::as_str)
                != request.receiver_version.as_deref())
    {
        return false;
    }
    let mut matches = Vec::new();
    let mut preceding_marker = None;
    for (index, event) in watch.events.iter().enumerate() {
        if !matches!(event.kind.as_str(), "ADDED" | "MODIFIED" | "DELETED")
            || event
                .object
                .pointer("/metadata/name")
                .and_then(Value::as_str)
                != Some(request.name.as_str())
            || event
                .object
                .pointer("/metadata/namespace")
                .and_then(Value::as_str)
                != Some(namespace)
            || identity(&event.object).is_none()
        {
            return false;
        }
        let current = annotation(&event.object);
        if current == Some(marker.id.as_str())
            && (event.kind == "ADDED" || (event.kind == "MODIFIED" && preceding_marker != current))
        {
            matches.push((index, event));
        }
        preceding_marker = if event.kind == "DELETED" {
            None
        } else {
            current
        };
    }
    let [(index, event)] = matches.as_slice() else {
        return false;
    };
    if event.kind != event_kind || (verb == "patch" && *index != 0) {
        return false;
    }
    identity(&completion.response).is_some_and(|response_identity| {
        let (uid, version) = response_identity;
        identity(&event.object) == Some((uid, version))
            && (verb != "patch" || request.receiver_uid.as_deref() == Some(uid))
            && version != watch.checkpoint
            && verify_native_pool_dispatch_result(
                kind,
                request,
                &completion.request,
                &completion.response,
                &event.object,
            )
            && same_spec(&completion.request, &completion.response, &event.object)
    })
}

fn identity(object: &Value) -> Option<(&str, &str)> {
    let uid = object.pointer("/metadata/uid")?.as_str()?;
    let version = object.pointer("/metadata/resourceVersion")?.as_str()?;
    (!uid.is_empty() && !version.is_empty() && version != "0").then_some((uid, version))
}

fn annotation(object: &Value) -> Option<&str> {
    object
        .get("metadata")?
        .get("annotations")?
        .get(DISPATCH_MARKER_ANNOTATION)?
        .as_str()
}

fn same_spec(request: &Value, response: &Value, watched: &Value) -> bool {
    let (Some(request_spec), Some(response_spec)) = (
        request.get("spec").and_then(Value::as_object),
        response.get("spec").and_then(Value::as_object),
    ) else {
        return false;
    };
    watched.get("spec").and_then(Value::as_object) == Some(response_spec)
        && request_spec
            .iter()
            .all(|(key, value)| response_spec.get(key) == Some(value))
}

#[cfg(test)]
mod tests;
