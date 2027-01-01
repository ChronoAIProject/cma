use k8s_openapi::api::core::v1::{
    PersistentVolumeClaim, PersistentVolumeClaimSpec, TypedLocalObjectReference,
    VolumeResourceRequirements,
};
use kube::ResourceExt;
use serde_json::json;

use super::home_export_job_shape::{export_shapes_match, ExportShapeField};
use super::home_snapshot_view_policy::{
    distinct_home_view_name, home_view_annotations_match, home_view_binding,
    home_view_metadata_matches, home_view_name_prefix, home_view_policy_matches,
    home_view_volume_name_valid, HomeViewBinding, HomeViewMetadata, HomeViewReference,
};

pub const LABEL: &str = "cma/home-view-managed-by";
const REQUEST: &str = "cma/home-view-request";
const DIGEST: &str = "cma/home-view-request-sha256";

pub struct HomeViewClaimInputs<'a> {
    pub namespace: &'a str,
    pub controller: &'a str,
    pub digest: &'a str,
    pub source_pvc: &'a str,
    pub request_json: &'a str,
    pub storage_class: &'a str,
    pub capacity_gib: u32,
    pub snapshot_reference: &'a str,
}

#[derive(Debug)]
pub enum HomeViewIdentityError<E> {
    Conflict,
    Record(E),
}

#[derive(Debug)]
pub struct InvalidHomeView;

#[derive(Debug)]
pub enum HomeViewObservationError {
    Releasing,
    Conflict,
}

// formal: core — Render the restored view name from the exact original 52-byte prefix. | provider::home_snapshot_view_policy::home_view_name_prefix
pub fn home_view_name(digest: &str) -> Option<String> {
    let prefix = home_view_name_prefix(digest.as_bytes())?;
    let prefix = std::str::from_utf8(prefix).ok()?;
    Some(format!("cma-view-{prefix}"))
}

// formal: core — Construct the original manifest with a distinct restored view name. | provider::home_snapshot_view_policy::distinct_home_view_name
pub fn desired_home_view(
    inputs: HomeViewClaimInputs<'_>,
) -> Result<PersistentVolumeClaim, InvalidHomeView> {
    let name = home_view_name(inputs.digest).ok_or(InvalidHomeView)?;
    if !distinct_home_view_name(&name, inputs.source_pvc) {
        return Err(InvalidHomeView);
    }
    serde_json::from_value(json!({
        "apiVersion":"v1", "kind":"PersistentVolumeClaim",
        "metadata":{
            "namespace":inputs.namespace, "name":name,
            "labels":{LABEL:inputs.controller},
            "annotations":{REQUEST:inputs.request_json, DIGEST:inputs.digest}
        },
        "spec":{
            "accessModes":["ReadWriteOncePod"], "volumeMode":"Filesystem",
            "storageClassName":inputs.storage_class,
            "resources":{"requests":{"storage":format!("{}Gi",inputs.capacity_gib)}},
            "dataSource":{
                "apiGroup":"snapshot.storage.k8s.io","kind":"VolumeSnapshot",
                "name":inputs.snapshot_reference
            }
        }
    }))
    .map_err(|_| InvalidHomeView)
}

// formal: no decision — Borrow the exact original recorded request annotation.
pub fn recorded_home_view_request(claim: &PersistentVolumeClaim) -> Option<&str> {
    claim.annotations().get(REQUEST).map(String::as_str)
}

// formal: core — Verify identity and execution policy against the exact canonical PVC. | provider::home_export_job_shape::export_shapes_match
pub fn validate_home_view<'a, E>(
    expected: &PersistentVolumeClaim,
    actual: &'a PersistentVolumeClaim,
    controller: &str,
    matches_request: impl FnOnce() -> Result<(), E>,
) -> Result<&'a str, HomeViewIdentityError<E>> {
    let expected_spec = expected
        .spec
        .as_ref()
        .ok_or(HomeViewIdentityError::Conflict)?;
    let actual_spec = actual
        .spec
        .as_ref()
        .ok_or(HomeViewIdentityError::Conflict)?;
    let actual_controller = actual.labels().get(LABEL).map(String::as_str);
    if !home_view_metadata_matches(
        HomeViewMetadata {
            namespace: expected.metadata.namespace.as_deref(),
            name: expected.metadata.name.as_deref(),
            controller: Some(controller),
            owner_count: 0,
        },
        HomeViewMetadata {
            namespace: actual.metadata.namespace.as_deref(),
            name: actual.metadata.name.as_deref(),
            controller: actual_controller,
            owner_count: actual
                .metadata
                .owner_references
                .as_deref()
                .unwrap_or_default()
                .len(),
        },
    ) {
        return Err(HomeViewIdentityError::Conflict);
    }
    matches_request().map_err(HomeViewIdentityError::Record)?;
    if !home_view_annotations_match(
        expected.annotations().get(DIGEST).map(String::as_str),
        actual.annotations().get(DIGEST).map(String::as_str),
    ) {
        return Err(HomeViewIdentityError::Conflict);
    }
    if !export_shapes_match(&claim_shape(expected_spec), &claim_shape(actual_spec)) {
        return Err(HomeViewIdentityError::Conflict);
    }
    if !claim_policy_matches(expected.metadata.namespace.as_deref(), expected_spec, actual_spec) {
        return Err(HomeViewIdentityError::Conflict);
    }
    actual
        .metadata
        .uid
        .as_deref()
        .ok_or(HomeViewIdentityError::Conflict)
}

// formal: core — Check the original filesystem policy and typed source references. | provider::home_snapshot_view_policy::home_view_policy_matches
pub(super) fn claim_policy_matches(
    namespace: Option<&str>,
    expected_spec: &PersistentVolumeClaimSpec,
    actual_spec: &PersistentVolumeClaimSpec,
) -> bool {
    home_view_policy_matches(
        actual_spec.volume_mode.as_deref(),
        actual_spec.selector.is_some(),
        actual_spec.volume_attributes_class_name.as_deref(),
        namespace,
        expected_spec.data_source.as_ref().map(project_local_source),
        actual_spec
            .data_source_ref
            .as_ref()
            .map(|reference| HomeViewReference {
                group: reference.api_group.as_deref(),
                kind: &reference.kind,
                name: &reference.name,
                namespace: reference.namespace.as_deref(),
            }),
    )
}

// formal: no decision — Project the typed local source and its three exact fields.
fn project_local_source(source: &TypedLocalObjectReference) -> HomeViewReference<'_> {
    let TypedLocalObjectReference {
        api_group,
        kind,
        name,
    } = source;
    HomeViewReference {
        group: api_group.as_deref(),
        kind,
        name,
        namespace: None,
    }
}

// formal: no decision — Project the original access modes, storage, resources and local source.
pub(super) fn claim_shape(spec: &PersistentVolumeClaimSpec) -> Vec<ExportShapeField<'_>> {
    use ExportShapeField::{Count, Presence, Text};

    let mut fields = Vec::new();
    fields.push(Presence(spec.access_modes.is_some()));
    if let Some(modes) = spec.access_modes.as_deref() {
        fields.push(Count(modes.len()));
        fields.extend(modes.iter().map(|name| Text(name)));
    }
    fields.extend([
        Presence(spec.storage_class_name.is_some()),
        Text(spec.storage_class_name.as_deref().unwrap_or_default()),
    ]);
    fields.push(Presence(spec.resources.is_some()));
    if let Some(VolumeResourceRequirements { limits, requests }) = spec.resources.as_ref() {
        for map in [limits, requests] {
            fields.push(Presence(map.is_some()));
            if let Some(map) = map {
                fields.push(Count(map.len()));
                for (name, quantity) in map {
                    fields.extend([Text(name), Text(&quantity.0)]);
                }
            }
        }
    }
    fields.push(Presence(spec.data_source.is_some()));
    if let Some(source) = spec.data_source.as_ref() {
        let source = project_local_source(source);
        fields.extend([
            Presence(source.group.is_some()),
            Text(source.group.unwrap_or_default()),
            Text(source.kind),
            Text(source.name),
        ]);
    }
    fields
}

// formal: core — Return only the exact valid backing volume, preserving deletion precedence. | provider::home_snapshot_view_policy::home_view_binding
pub fn observe_home_view(
    claim: &PersistentVolumeClaim,
) -> Result<Option<&str>, HomeViewObservationError> {
    let phase = claim
        .status
        .as_ref()
        .and_then(|status| status.phase.as_deref());
    let volume = claim
        .spec
        .as_ref()
        .and_then(|spec| spec.volume_name.as_deref());
    match home_view_binding(claim.metadata.deletion_timestamp.is_some(), phase, volume) {
        HomeViewBinding::Releasing => Err(HomeViewObservationError::Releasing),
        HomeViewBinding::Conflict => Err(HomeViewObservationError::Conflict),
        HomeViewBinding::Pending => Ok(None),
        HomeViewBinding::Bound(name) => {
            let text = name.chars().collect::<Vec<_>>();
            if !home_view_volume_name_valid(&text) {
                return Err(HomeViewObservationError::Conflict);
            }
            Ok(Some(name))
        }
    }
}
