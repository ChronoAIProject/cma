use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn cleanup_pod_metadata_rule(
    namespace: Option<&str>, watched: &str, uid: Option<&str>, name: &str,
) -> bool {
    match (namespace, uid) {
        (Some(ns), Some(identity)) => ns@ == watched@ && identity@.len() > 0 && name@.len() > 0,
        _ => false,
    }
}

pub open spec fn cleanup_watch_end_rule(marker: Option<&str>, version: &str) -> bool {
    marker.is_some() && marker->Some_0@ == "true"@ && version@.len() > 0 && version@ != "0"@
}

pub open spec fn cleanup_pod_owner_rule(
    kind: &str, name: &str, uid: &str, claim_name: &str, claim_uid: &str, retained_member: bool,
) -> bool {
    !(uid@ != claim_uid@ && !retained_member && (kind@ != "SandboxClaim"@ || name@ != claim_name@))
}

pub open spec fn cleanup_pod_orphan_rule(
    owners: usize, controller: Option<bool>, pod: &str, parent: &str, cold: bool, warm: bool,
) -> bool {
    !(owners != 1 || controller != Some(true) || pod@ != parent@ || (!cold && !warm))
}

pub open spec fn cleanup_provenance_hex_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn cleanup_provenance_hex_rule(bytes: Seq<u8>, size: usize) -> bool {
    bytes.len() == size
        && forall |index: int| 0 <= index < bytes.len() ==> cleanup_provenance_hex_byte(#[trigger] bytes[index])
}

pub open spec fn cleanup_parent_anchor_rule(
    namespace: Option<&str>, name: &str, uid: Option<&str>,
    expected_namespace: &str, expected_name: &str, expected_uid: &str,
) -> bool {
    match (namespace, uid) {
        (Some(observed_namespace), Some(observed_uid)) =>
            observed_namespace@ == expected_namespace@ && name@ == expected_name@ && observed_uid@ == expected_uid@,
        _ => false,
    }
}

pub open spec fn cleanup_parent_controller_rule(
    controller: Option<NativeOwnerReference<'_>>, valid_ids: bool, claim_name: &str, claim_uid: &str,
) -> bool {
    match controller {
        Some(owner) => {
            &&& valid_ids && owner.controller == Some(true)
            &&& owner.api_version@ == NATIVE_POOL_API_VERSION@
            &&& (owner.kind@ == "SandboxClaim"@ || owner.kind@ == "SandboxWarmPool"@)
            &&& owner.name@ != claim_name@ && owner.uid@ != claim_uid@
        }
        None => false,
    }
}

}
