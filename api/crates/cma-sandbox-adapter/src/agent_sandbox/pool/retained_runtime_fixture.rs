//! Provider objects for retained native authority fixtures.

use cma_runtime_wire::home_volume::HomeVolumePolicy;
use kube::api::DynamicObject;
use serde_json::{json, Value};

use super::NATIVE_HOME_ANNOTATION;
use crate::NATIVE_POOL_API_VERSION;

/// The exact Home and ownership fields supplied by the application fixture.
pub struct FixtureHome<'a> {
    pub namespace: &'a str,
    pub member_name: &'a str,
    pub member_uid: &'a str,
    pub claim_name: &'a str,
    pub claim_uid: &'a str,
    pub pvc_name: &'a str,
    pub pvc_uid: &'a str,
    pub pool_digest: &'a str,
    pub policy: &'a HomeVolumePolicy,
}

// formal: no decision — Populate the fixture Claim coordinates and carry the supplied Home origin annotation.
pub fn assigned_claim(
    mut claim: DynamicObject,
    member_name: &str,
    claim_uid: &str,
    version: &str,
    origin_json: String,
) -> DynamicObject {
    claim.metadata.uid = Some(claim_uid.into());
    claim.metadata.resource_version = Some(version.into());
    claim
        .metadata
        .annotations
        .get_or_insert_with(Default::default)
        .insert(NATIVE_HOME_ANNOTATION.into(), origin_json);
    claim.data["status"] = json!({"sandbox": {"name": member_name}});
    claim
}

// formal: no decision — Encode the pre-rendered fixture member and its original Claim and PVC ownership chain.
pub fn runtime_objects(
    claim: DynamicObject,
    member: DynamicObject,
    home: FixtureHome<'_>,
) -> (Value, Value, Value) {
    let mut member = serde_json::to_value(member).unwrap();
    member["metadata"]["uid"] = json!(home.member_uid);
    member["metadata"]["resourceVersion"] = json!("7");
    member["metadata"]["generation"] = json!(1);
    member["metadata"]["ownerReferences"] = json!([{
        "apiVersion": NATIVE_POOL_API_VERSION, "kind": "SandboxClaim", "controller": true,
        "name": home.claim_name, "uid": home.claim_uid
    }]);
    member["status"] = json!({"conditions":[{
        "type": "Ready", "status": "True", "observedGeneration": 1
    }]});
    let volume = json!({
        "apiVersion": "v1", "kind": "PersistentVolumeClaim",
        "metadata": {
            "name": home.pvc_name, "namespace": home.namespace,
            "uid": home.pvc_uid, "resourceVersion": "9",
            "labels": {"cma/pool-config": &home.pool_digest[..52]},
            "annotations": {"cma/home-layout": home.policy.native_layout()},
            "ownerReferences": [{"apiVersion": member["apiVersion"], "kind": "Sandbox",
                "controller": true, "name": home.member_name, "uid": home.member_uid}]
        },
        "spec": {
            "storageClassName": home.policy.storage_class, "accessModes": ["ReadWriteOncePod"],
            "volumeMode": "Filesystem",
            "resources": {"requests": {"storage": format!("{}Gi", home.policy.capacity_gib)}}
        }
    });
    (serde_json::to_value(claim).unwrap(), member, volume)
}
