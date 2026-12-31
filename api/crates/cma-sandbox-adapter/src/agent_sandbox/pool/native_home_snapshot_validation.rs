//! Kubernetes observation of the original native Home snapshot.
use super::native_home_snapshot_policy::{
    snapshot_already_exists, snapshot_content_lookup, snapshot_content_uid, snapshot_exact_fields,
    snapshot_has_ready_handle, snapshot_identity_text, snapshot_label_byte, snapshot_label_syntax,
    snapshot_object_identity, snapshot_request_matches, snapshot_subdomain, SnapshotContentLookup,
};
pub use cma_runtime_wire::agent_sandbox::model::dns_label;
use kube::{api::DynamicObject, Api, ResourceExt};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

pub const MANAGED_LABEL: &str = "cma/native-home-backup-managed-by";
pub const BACKUP_OF_LABEL: &str = "cma/backup-of";
pub const BACKUP_ID_LABEL: &str = "cma/backup-id";
pub const REQUEST_ANNOTATION: &str = "cma/native-home-backup-request";

pub struct SnapshotExpectation<'a> {
    pub namespace: &'a str,
    pub deployment: &'a str,
    pub name: String,
    pub backup_of: &'a str,
    pub backup_id: &'a str,
    pub request_json: String,
    pub spec: Value,
}

#[derive(Debug)]
pub struct SnapshotFacts {
    pub uid: String,
    pub content_name: Option<String>,
    pub creation_time: Option<String>,
    pub ready: bool,
}

#[derive(Debug)]
pub struct SnapshotRead {
    pub facts: SnapshotFacts,
    pub content_uid: Option<String>,
    pub handle: Option<String>,
}

// formal: blocked — Read the exact named content only after validating the observed snapshot. | Kubernetes Api and Serde JSON | Preserve the actual refusal and require content and a handle when ready. | native_home_snapshot::snapshot_validation_preserves_typed_refusals
pub async fn observe_snapshot<E>(
    contents: &Api<DynamicObject>,
    expected: &SnapshotExpectation<'_>,
    snapshot: &DynamicObject,
    api_error: impl FnOnce(kube::Error) -> E,
    rejected: impl Fn(&str) -> E,
) -> Result<SnapshotRead, E> {
    let facts = validate_snapshot(snapshot, expected).map_err(&rejected)?;
    let (content_uid, handle) =
        match snapshot_content_lookup(facts.content_name.as_deref(), facts.ready) {
            SnapshotContentLookup::Named(name) => {
                let content = contents.get(name).await.map_err(api_error)?;
                let (uid, handle) =
                    validate_content(&content, expected.namespace, &facts.uid, &expected.name)
                        .map_err(&rejected)?;
                (Some(uid), handle)
            }
            SnapshotContentLookup::MissingReadyContent => {
                return Err(rejected(
                    "native home snapshot is ready without content identity",
                ));
            }
            SnapshotContentLookup::Pending => (None, None),
        };
    if !snapshot_has_ready_handle(facts.ready, handle.as_deref()) {
        return Err(rejected(
            "native home snapshot is ready without copy handle",
        ));
    }
    Ok(SnapshotRead {
        facts,
        content_uid,
        handle,
    })
}

// formal: blocked — Inspect the original snapshot identity and status in provider order. | Kubernetes DynamicObject and Serde JSON | Require exact metadata and spec before interpreting ready, error, creation time and named content. | native_home_snapshot::snapshot_validation_preserves_typed_refusals
pub fn validate_snapshot(
    snapshot: &DynamicObject,
    expected: &SnapshotExpectation<'_>,
) -> Result<SnapshotFacts, &'static str> {
    let metadata = &snapshot.metadata;
    let labels = snapshot.labels();
    if !snapshot_object_identity(
        (
            metadata.namespace.as_deref(),
            metadata.name.as_deref(),
            metadata.uid.as_deref(),
        ),
        (expected.namespace, &expected.name),
        metadata.deletion_timestamp.is_some(),
        metadata
            .owner_references
            .as_ref()
            .is_some_and(|owners| !owners.is_empty()),
    ) || !snapshot_exact_fields(
        (
            labels.get(MANAGED_LABEL).map(String::as_str),
            labels.get(BACKUP_OF_LABEL).map(String::as_str),
            labels.get(BACKUP_ID_LABEL).map(String::as_str),
        ),
        (expected.deployment, expected.backup_of, expected.backup_id),
    ) || !snapshot_request_matches(
        snapshot
            .annotations()
            .get(REQUEST_ANNOTATION)
            .map(String::as_str),
        &expected.request_json,
        snapshot.data.get("spec") == Some(&expected.spec),
    ) {
        return Err("native home snapshot identity changed");
    }
    let uid = metadata.uid.clone().unwrap_or_default();
    let status = match snapshot.data.get("status") {
        None => None,
        Some(Value::Object(status)) => Some(status),
        Some(_) => return Err("native home snapshot status is malformed"),
    };
    let ready = match status.and_then(|status| status.get("readyToUse")) {
        None => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err("native home snapshot ready state is malformed"),
    };
    if status.is_some_and(|status| status.contains_key("error")) {
        return Err("native home snapshot reports provider error");
    }
    let creation_time = match status.and_then(|status| status.get("creationTime")) {
        None => None,
        Some(Value::String(value)) => {
            parse_creation_time(value)?;
            Some(value.clone())
        }
        Some(_) => return Err("native home snapshot creation time is malformed"),
    };
    let content_name = match status.and_then(|status| status.get("boundVolumeSnapshotContentName"))
    {
        None => None,
        Some(Value::String(value)) if !value.is_empty() => Some(value.clone()),
        Some(_) => return Err("native home snapshot content identity is malformed"),
    };
    Ok(SnapshotFacts {
        uid,
        content_name,
        creation_time,
        ready,
    })
}

// formal: blocked — Inspect the original reference and content status in provider order. | Kubernetes DynamicObject and Serde JSON | Bind the content UID and copy handle to the exact namespace, snapshot name and snapshot UID. | native_home_snapshot::snapshot_validation_preserves_typed_refusals
pub fn validate_content(
    content: &DynamicObject,
    namespace: &str,
    snapshot_uid: &str,
    snapshot_name: &str,
) -> Result<(String, Option<String>), &'static str> {
    let content_uid = snapshot_content_uid(
        content.metadata.deletion_timestamp.is_some(),
        content.metadata.uid.as_deref(),
    )?;
    let reference = content
        .data
        .pointer("/spec/volumeSnapshotRef")
        .and_then(Value::as_object)
        .ok_or("native snapshot content reference is malformed")?;
    if !snapshot_exact_fields(
        (
            reference.get("name").and_then(Value::as_str),
            reference.get("namespace").and_then(Value::as_str),
            reference.get("uid").and_then(Value::as_str),
        ),
        (snapshot_name, namespace, snapshot_uid),
    ) {
        return Err("native snapshot content points to another snapshot");
    }
    let status = match content.data.get("status") {
        None => None,
        Some(Value::Object(status)) => Some(status),
        Some(_) => return Err("native snapshot content status is malformed"),
    };
    if status.is_some_and(|status| status.contains_key("error")) {
        return Err("native snapshot content reports provider error");
    }
    let handle = match status.and_then(|status| status.get("snapshotHandle")) {
        None => None,
        Some(Value::String(value)) if !value.is_empty() => Some(value.clone()),
        Some(_) => return Err("native snapshot copy handle is malformed"),
    };
    Ok((content_uid.to_owned(), handle))
}

// formal: blocked — Match the provider creation boundary on the original status object. | Kubernetes DynamicObject and RFC3339 | Absence precedes the parse, and malformed data retains its original refusal. | native_home_snapshot::snapshot_validation_preserves_typed_refusals
pub fn object_reports_cut(snapshot: &DynamicObject) -> Result<bool, &'static str> {
    object_creation_time(snapshot).map(|creation_time| creation_time.is_some())
}

// formal: blocked — Extract the original validated optional creation time. | Kubernetes JSON status and RFC3339 | Return the original text only after parsing, leaving absent and malformed evidence distinct. | native_home_snapshot::native_snapshot_existing_source_guard_uses_creation_time
pub(super) fn object_creation_time(snapshot: &DynamicObject) -> Result<Option<&str>, &'static str> {
    match snapshot.data.get("status") {
        None => Ok(None),
        Some(Value::Object(status)) => match status.get("creationTime") {
            None => Ok(None),
            Some(Value::String(value)) => {
                parse_creation_time(value)?;
                Ok(Some(value))
            }
            Some(_) => Err("native home snapshot creation time is malformed"),
        },
        Some(_) => Err("native home snapshot status is malformed"),
    }
}

// formal: blocked — Parse the actual provider creation time as RFC3339. | time OffsetDateTime | Pass the parsed time or the original malformed refusal. | native_home_snapshot::snapshot_validation_preserves_typed_refusals
pub fn parse_creation_time(value: &str) -> Result<OffsetDateTime, &'static str> {
    OffsetDateTime::parse(value, &Rfc3339)
        .map_err(|_| "native home snapshot creation time is malformed")
}

// formal: blocked — Construct the original provider Snapshot using its retained intent and metadata. | Serde JSON and Kubernetes DynamicObject | Keep the exact API version, labels, request annotation and spec. | native_home_snapshot::snapshot_validation_preserves_typed_refusals
pub fn desired_snapshot(expected: &SnapshotExpectation<'_>) -> Result<DynamicObject, &'static str> {
    serde_json::from_value(json!({
        "apiVersion":"snapshot.storage.k8s.io/v1", "kind":"VolumeSnapshot",
        "metadata":{
            "name":expected.name,"namespace":expected.namespace,
            "labels":{MANAGED_LABEL:expected.deployment,BACKUP_OF_LABEL:expected.backup_of,BACKUP_ID_LABEL:expected.backup_id},
            "annotations":{REQUEST_ANNOTATION:expected.request_json}
        },
        "spec":expected.spec
    }))
    .map_err(|_| "invalid native home snapshot object")
}

// formal: no decision — Construct the existing typed CSI snapshot specification.
pub fn desired_spec(snapshot_class: &str, pvc_name: &str) -> Value {
    json!({
        "volumeSnapshotClassName":snapshot_class,
        "source":{"persistentVolumeClaimName":pvc_name}
    })
}

pub struct SnapshotNameInput<'a> {
    pub backup_id: &'a str,
    pub backup_of: &'a str,
    pub namespace: &'a str,
    pub pvc_name: &'a str,
    pub pvc_uid: &'a str,
    pub snapshot_class: &'a str,
    pub epoch: u64,
}

// formal: blocked — Derive the stable name with the original framed fields. | SHA-256 | Keep the prefix, field order, lengths and big-endian epoch. | native_home_snapshot::snapshot_validation_preserves_typed_refusals
pub fn snapshot_name(request: SnapshotNameInput<'_>) -> String {
    let mut digest = Sha256::new();
    digest.update(b"cma-native-home-backup-v1\0");
    for value in [
        request.backup_id,
        request.backup_of,
        request.namespace,
        request.pvc_name,
        request.pvc_uid,
        request.snapshot_class,
    ] {
        digest.update((value.len() as u64).to_be_bytes());
        digest.update(value.as_bytes());
    }
    digest.update(request.epoch.to_be_bytes());
    format!("cma-home-backup-{:x}", digest.finalize())
}

// formal: blocked — Qualify the actual Kubernetes label bytes. | ASCII byte classification | Keep the original length, alphabet and alphanumeric ends. | native_home_snapshot::snapshot_validation_preserves_typed_refusals
pub fn label_value(value: &str) -> bool {
    let bytes = value.as_bytes();
    snapshot_label_syntax(bytes.len(), bytes.first().copied(), bytes.last().copied())
        && bytes.iter().copied().all(snapshot_label_byte)
}

// formal: blocked — Check each label using the original DNS grammar. | Rust split and verified Wire DNS label predicate | Refuse empty names, empty labels and lengths above 253 bytes. | native_home_snapshot::snapshot_validation_preserves_typed_refusals
pub fn dns_subdomain(value: &str) -> bool {
    snapshot_subdomain(value.len(), value.split('.').all(dns_label))
}

// formal: blocked — Qualify the exact provider identity text. | Unicode whitespace and control classification | Refuse empty identities, trim differences and any control character. | native_home_snapshot::snapshot_validation_preserves_typed_refusals
pub fn identity_value(value: &str) -> bool {
    snapshot_identity_text(value, value.trim(), value.chars().any(char::is_control))
}

// formal: blocked — Identify the original Kubernetes create conflict that permits readback. | kube Error API response | Only 409 AlreadyExists reaches the existing named readback. | native_home_snapshot::snapshot_validation_preserves_typed_refusals
pub fn is_already_exists(error: &kube::Error) -> bool {
    matches!(error, kube::Error::Api(response) if snapshot_already_exists(response.code, &response.reason))
}
