use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;
use kube::{api::DynamicObject, ResourceExt};
use serde_json::{json, Value};

use super::{
    home_snapshot_identity_policy::{
        home_snapshot_capture_valid, home_snapshot_health, home_snapshot_spec_matches,
        home_snapshot_status_field, HomeSnapshotHealth, HomeSnapshotSpec,
    },
    home_snapshot_view_policy::{
        home_view_annotations_match, home_view_metadata_matches, home_view_name_prefix,
        HomeViewMetadata,
    },
};

const REQUEST: &str = "cma/home-snapshot-request";
const DIGEST: &str = "cma/home-snapshot-request-sha256";
pub const LABEL: &str = "cma/home-snapshot-managed-by";

pub struct HomeSnapshotInputs<'a> {
    pub namespace: &'a str,
    pub controller: &'a str,
    pub name: &'a str,
    pub digest: &'a str,
    pub class: &'a str,
    pub source_pvc: &'a str,
    pub request_json: &'a str,
}

#[derive(Debug)]
pub struct InvalidHomeSnapshot;

#[derive(Debug)]
pub enum HomeSnapshotIdentityError<E> {
    Conflict,
    Record(E),
}

#[derive(Debug)]
pub enum HomeSnapshotStatusError {
    Releasing,
    CaptureFailed,
    Conflict,
}

pub struct HomeSnapshotStatus<'a> {
    pub captured_at: Option<&'a str>,
    pub ready: bool,
}

// formal: core — Render the original captured snapshot name from the checked 52-byte prefix. | provider::home_snapshot_view_policy::home_view_name_prefix
pub fn home_snapshot_name(digest: &str) -> Option<String> {
    let prefix = home_view_name_prefix(digest.as_bytes())?;
    let prefix = std::str::from_utf8(prefix).ok()?;
    Some(format!("cma-save-{prefix}"))
}

// formal: no decision — Encode the original literal Kubernetes manifest from checked fields.
pub fn desired_home_snapshot(
    inputs: HomeSnapshotInputs<'_>,
) -> Result<DynamicObject, InvalidHomeSnapshot> {
    serde_json::from_value(json!({
        "apiVersion":"snapshot.storage.k8s.io/v1", "kind":"VolumeSnapshot",
        "metadata":{
            "namespace":inputs.namespace,
            "name":inputs.name,
            "labels":{LABEL:inputs.controller},
            "annotations":{REQUEST:inputs.request_json, DIGEST:inputs.digest}
        },
        "spec":{
            "volumeSnapshotClassName":inputs.class,
            "source":{"persistentVolumeClaimName":inputs.source_pvc}
        }
    }))
    .map_err(|_| InvalidHomeSnapshot)
}

// formal: no decision — Borrow the original request annotation for typed decoding.
pub fn recorded_home_snapshot_request(snapshot: &DynamicObject) -> Option<&str> {
    snapshot.annotations().get(REQUEST).map(String::as_str)
}

// formal: core — Require exact metadata, typed request, digest and dynamic manifest shape. | provider::home_snapshot_identity_policy::home_snapshot_spec_matches
pub fn validate_home_snapshot<'a, E>(
    expected: &DynamicObject,
    actual: &'a DynamicObject,
    controller: &str,
    matches_request: impl FnOnce() -> Result<(), E>,
) -> Result<&'a str, HomeSnapshotIdentityError<E>> {
    let metadata = &actual.metadata;
    if !home_view_metadata_matches(
        HomeViewMetadata {
            namespace: expected.metadata.namespace.as_deref(),
            name: expected.metadata.name.as_deref(),
            controller: Some(controller),
            owner_count: 0,
        },
        HomeViewMetadata {
            namespace: metadata.namespace.as_deref(),
            name: metadata.name.as_deref(),
            controller: actual.labels().get(LABEL).map(String::as_str),
            owner_count: metadata
                .owner_references
                .as_deref()
                .unwrap_or_default()
                .len(),
        },
    ) {
        return Err(HomeSnapshotIdentityError::Conflict);
    }
    matches_request().map_err(HomeSnapshotIdentityError::Record)?;
    let canonical = expected.data.get("spec").and_then(Value::as_object);
    let class = canonical
        .and_then(|spec| spec.get("volumeSnapshotClassName"))
        .and_then(Value::as_str)
        .ok_or(HomeSnapshotIdentityError::Conflict)?;
    let source_pvc = canonical
        .and_then(|spec| spec.get("source"))
        .and_then(Value::as_object)
        .and_then(|source| source.get("persistentVolumeClaimName"))
        .and_then(Value::as_str)
        .ok_or(HomeSnapshotIdentityError::Conflict)?;
    let spec = actual.data.get("spec").and_then(Value::as_object);
    let source = spec
        .and_then(|spec| spec.get("source"))
        .and_then(Value::as_object);
    if !home_view_annotations_match(
        expected.annotations().get(DIGEST).map(String::as_str),
        actual.annotations().get(DIGEST).map(String::as_str),
    ) {
        return Err(HomeSnapshotIdentityError::Conflict);
    }
    if !home_snapshot_spec_matches(
        class,
        source_pvc,
        HomeSnapshotSpec {
            fields: spec.map_or(0, |spec| spec.len()),
            class: spec
                .and_then(|spec| spec.get("volumeSnapshotClassName"))
                .and_then(Value::as_str),
            source_fields: source.map(|source| source.len()),
            source_pvc: source
                .and_then(|source| source.get("persistentVolumeClaimName"))
                .and_then(Value::as_str),
        },
    ) {
        return Err(HomeSnapshotIdentityError::Conflict);
    }
    metadata
        .uid
        .as_deref()
        .ok_or(HomeSnapshotIdentityError::Conflict)
}

// formal: core — Keep deletion, controller failure and malformed capture refusals in their original order. | provider::home_snapshot_identity_policy::home_snapshot_capture_valid
pub fn observed_home_snapshot(
    snapshot: &DynamicObject,
) -> Result<HomeSnapshotStatus<'_>, HomeSnapshotStatusError> {
    match home_snapshot_health(
        snapshot.metadata.deletion_timestamp.is_some(),
        snapshot
            .data
            .pointer("/status/error")
            .is_some_and(|error| !error.is_null()),
    ) {
        HomeSnapshotHealth::Releasing => return Err(HomeSnapshotStatusError::Releasing),
        HomeSnapshotHealth::CaptureFailed => return Err(HomeSnapshotStatusError::CaptureFailed),
        HomeSnapshotHealth::ReadStatus => (),
    }
    let captured_at = home_snapshot_status_field(
        snapshot
            .data
            .pointer("/status/creationTime")
            .filter(|value| !value.is_null())
            .map(Value::as_str),
    )
    .map_err(|_| HomeSnapshotStatusError::Conflict)?;
    if let Some(stamp) = captured_at {
        let _: Time = serde_json::from_value(Value::String(stamp.to_owned()))
            .map_err(|_| HomeSnapshotStatusError::Conflict)?;
    }
    let ready = home_snapshot_status_field(
        snapshot
            .data
            .pointer("/status/readyToUse")
            .filter(|value| !value.is_null())
            .map(Value::as_bool),
    )
    .map_err(|_| HomeSnapshotStatusError::Conflict)?
    .unwrap_or(false);
    let content = snapshot
        .data
        .pointer("/status/boundVolumeSnapshotContentName")
        .and_then(Value::as_str);
    if !home_snapshot_capture_valid(captured_at, ready, content) {
        return Err(HomeSnapshotStatusError::Conflict);
    }
    Ok(HomeSnapshotStatus { captured_at, ready })
}
