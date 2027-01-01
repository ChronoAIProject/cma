use std::collections::BTreeMap;

use cma_runtime_wire::home_volume::{HomeVolumeMode, HomeVolumePolicy, HomeVolumeRequest};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::ResourceExt;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::{
    home_export_job_shape::{
        export_shapes_match, home_claim_mode_tag, ExportShapeField, HomeClaimMode,
    },
    home_snapshot_view_identity::{claim_policy_matches, claim_shape},
    home_snapshot_view_policy::{
        home_view_annotations_match, home_view_name_prefix, HomeViewMetadata,
    },
    home_volume_identity_policy::{
        home_claim_identity_matches, home_claim_origin_matches, home_claim_storage_matches,
        qualified_home_claim_uid,
    },
};

const REQUEST_ANNOTATION: &str = "cma/home-allocation";
const DIGEST_ANNOTATION: &str = "cma/home-request-sha256";
const CONTROLLER_LABEL: &str = "cma/home-managed-by";

pub struct HomeClaimInputs<'a> {
    pub namespace: &'a str,
    pub controller: &'a str,
    pub name: &'a str,
    pub storage_class: &'a str,
    pub capacity_gib: u32,
    pub template_name: &'a str,
    pub request_json: &'a str,
    pub request_digest: &'a str,
}

#[derive(Debug)]
pub struct InvalidHomeClaim;

// formal: core — Use the original actual digest input and the checked prefix. | provider::home_snapshot_view_policy::home_view_name_prefix
pub fn home_claim_name(volume_id: &str) -> String {
    let digest = format!("{:x}", Sha256::digest(volume_id.as_bytes()));
    let prefix = home_view_name_prefix(digest.as_bytes()).expect("SHA-256 hex has 64 bytes");
    let prefix = std::str::from_utf8(prefix).expect("SHA-256 hex is ASCII");
    format!("cma-home-{prefix}")
}

// formal: no decision — Decode the original allocation annotation with Serde's Home request schema.
pub fn recorded_home_claim_request(
    claim: &PersistentVolumeClaim,
) -> Result<HomeVolumeRequest, InvalidHomeClaim> {
    let encoded = claim
        .annotations()
        .get(REQUEST_ANNOTATION)
        .ok_or(InvalidHomeClaim)?;
    serde_json::from_str(encoded).map_err(|_| InvalidHomeClaim)
}

// formal: blocked — Project the exact persisted Home layout. | Runtime Wire HomeVolumeMode | Each native layout and the legacy layout retain their own tag. | home_volume_identity::raw_home_modes_keep_route_and_tag
pub fn project_home_claim_mode(mode: HomeVolumeMode) -> HomeClaimMode {
    match mode {
        HomeVolumeMode::LegacySnapshot => HomeClaimMode::LegacySnapshot,
        HomeVolumeMode::NativeVctEmptyV1 => HomeClaimMode::NativeVctEmpty,
        HomeVolumeMode::NativeVctFullHomeV2 => HomeClaimMode::NativeVctFullHome,
    }
}

// formal: core — Borrow the immutable policy fields and use the checked mode tag. | provider::home_export_job_shape::home_claim_mode_tag
pub fn home_policy_fields(policy: &HomeVolumePolicy) -> [ExportShapeField<'_>; 5] {
    use ExportShapeField::{Text, Unsigned};

    let HomeVolumePolicy {
        mode,
        storage_class,
        capacity_gib,
        template_name,
        template_generation,
    } = policy;
    let mode = home_claim_mode_tag(project_home_claim_mode(*mode));
    [
        Unsigned(mode),
        Text(storage_class),
        Unsigned(u64::from(*capacity_gib)),
        Text(template_name),
        Text(template_generation),
    ]
}

// formal: no decision — Project the original request and every field of its optional provider scope.
fn home_request_fields(request: &HomeVolumeRequest) -> Vec<ExportShapeField<'_>> {
    use ExportShapeField::{Presence, Text};

    let HomeVolumeRequest {
        volume_id,
        sandbox_id,
        policy,
        scope,
    } = request;
    let mut fields = vec![Text(volume_id), Text(sandbox_id)];
    fields.extend(home_policy_fields(policy));
    fields.push(Presence(scope.is_some()));
    if let Some(scope) = scope.as_ref() {
        fields.push(Text(scope.as_str()));
    }
    fields
}

// formal: no decision — Encode the original PVC manifest from checked canonical values.
pub fn desired_home_claim(
    inputs: HomeClaimInputs<'_>,
) -> Result<PersistentVolumeClaim, InvalidHomeClaim> {
    let annotations = BTreeMap::from([
        (REQUEST_ANNOTATION, inputs.request_json),
        (DIGEST_ANNOTATION, inputs.request_digest),
    ]);
    serde_json::from_value(json!({
        "apiVersion":"v1", "kind":"PersistentVolumeClaim",
        "metadata":{
            "name":inputs.name, "namespace":inputs.namespace,
            "labels":{CONTROLLER_LABEL:inputs.controller}, "annotations":annotations
        },
        "spec":{
            "accessModes":["ReadWriteOncePod"], "volumeMode":"Filesystem",
            "storageClassName":inputs.storage_class,
            "resources":{"requests":{"storage":format!("{}Gi",inputs.capacity_gib)}},
            "dataSource":{"apiGroup":"snapshot.storage.k8s.io","kind":"VolumeSnapshot","name":inputs.template_name}
        }
    })).map_err(|_| InvalidHomeClaim)
}

// formal: core — Compare the original namespace, typed storage shape and policy. | provider::home_volume_identity_policy::home_claim_storage_matches
pub fn validate_home_claim_storage(
    desired: &PersistentVolumeClaim,
    claim: &PersistentVolumeClaim,
) -> Result<(), InvalidHomeClaim> {
    let expected_spec = desired.spec.as_ref().ok_or(InvalidHomeClaim)?;
    let actual_spec = claim.spec.as_ref().ok_or(InvalidHomeClaim)?;
    let same_namespace = home_view_annotations_match(
        desired.metadata.namespace.as_deref(),
        claim.metadata.namespace.as_deref(),
    );
    let same_storage = export_shapes_match(&claim_shape(expected_spec), &claim_shape(actual_spec));
    let allowed_policy = claim_policy_matches(
        desired.metadata.namespace.as_deref(),
        expected_spec,
        actual_spec,
    );
    if !home_claim_storage_matches(same_namespace, same_storage, allowed_policy) {
        return Err(InvalidHomeClaim);
    }
    Ok(())
}

// formal: core — Require the actual UID and request-label prefix before trusting the typed native origin name. | provider::home_volume_identity_policy::home_claim_origin_matches
pub fn check_home_claim_origin(
    claim: &PersistentVolumeClaim,
    origin_uid: &str,
    request_digest: &str,
    label_key: &str,
) -> Result<(), InvalidHomeClaim> {
    let prefix = home_view_name_prefix(request_digest.as_bytes()).ok_or(InvalidHomeClaim)?;
    let prefix = std::str::from_utf8(prefix).map_err(|_| InvalidHomeClaim)?;
    if !home_claim_origin_matches(
        origin_uid,
        prefix,
        claim.metadata.uid.as_deref(),
        claim.labels().get(label_key).map(String::as_str),
    ) {
        return Err(InvalidHomeClaim);
    }
    Ok(())
}

// formal: core — Require the original nonempty UID, then compare the typed recorded request and exact provider metadata. | provider::home_volume_identity_policy::home_claim_identity_matches
pub fn validate_home_claim_identity<'a>(
    desired: &PersistentVolumeClaim,
    claim: &'a PersistentVolumeClaim,
    request: &HomeVolumeRequest,
) -> Result<&'a str, InvalidHomeClaim> {
    let metadata = &claim.metadata;
    let uid = qualified_home_claim_uid(metadata.uid.as_deref()).ok_or(InvalidHomeClaim)?;
    let recorded = recorded_home_claim_request(claim)?;
    if !home_claim_identity_matches(
        HomeViewMetadata {
            namespace: desired.metadata.namespace.as_deref(),
            name: desired.metadata.name.as_deref(),
            controller: desired.labels().get(CONTROLLER_LABEL).map(String::as_str),
            owner_count: 0,
        },
        HomeViewMetadata {
            namespace: metadata.namespace.as_deref(),
            name: metadata.name.as_deref(),
            controller: claim.labels().get(CONTROLLER_LABEL).map(String::as_str),
            owner_count: metadata
                .owner_references
                .as_deref()
                .unwrap_or_default()
                .len(),
        },
        &home_request_fields(request),
        &home_request_fields(&recorded),
        desired
            .annotations()
            .get(DIGEST_ANNOTATION)
            .map(String::as_str),
        claim
            .annotations()
            .get(DIGEST_ANNOTATION)
            .map(String::as_str),
    ) {
        return Err(InvalidHomeClaim);
    }
    Ok(uid)
}
