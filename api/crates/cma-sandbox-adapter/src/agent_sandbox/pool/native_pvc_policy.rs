//! Admission of the original controller-owned native Home PVC.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("native_pvc_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_pvc_namespace_rule(native, namespace, expected, result)))]
pub fn native_pvc_namespace_matches(native: bool, namespace: Option<&str>, expected: &str) -> bool {
    native && matches!(namespace, Some(value) if value == expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_pvc_identity_rule(observed, expected, deleting, result)))]
pub fn native_pvc_identity_matches(
    observed: (&str, Option<&str>, Option<&str>),
    expected: (&str, &str),
    deleting: bool,
) -> bool {
    observed.0 == expected.0
        && matches!(observed.1, Some(value) if value == expected.1)
        && matches!(observed.2, Some(value) if !value.is_empty())
        && !deleting
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_pvc_storage_rule(shape, references, result)))]
pub fn native_pvc_storage_matches(
    shape: (bool, bool, Option<&str>, bool),
    references: (bool, bool, bool, bool),
) -> bool {
    let (storage_class, access_modes, volume_mode, resources) = shape;
    let (source, source_ref, selector, attributes_class) = references;
    storage_class
        && access_modes
        && match volume_mode {
            None => true,
            Some(mode) => mode == "Filesystem",
        }
        && resources
        && !source
        && !source_ref
        && !selector
        && !attributes_class
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_pvc_owner_rule(observed, member, uid, result)))]
pub fn native_pvc_owner_matches(
    observed: (usize, Option<(&str, &str, &str, &str, Option<bool>)>),
    member: Option<&str>,
    uid: &str,
) -> bool {
    match (observed, member) {
        ((1, Some((api, kind, name, owner_uid, controller))), Some(member)) => {
            native_pvc_controller_reference(api, kind, controller)
                && name == member
                && owner_uid == uid
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_pvc_binding_rule(labels, owner, result)))]
pub fn native_pvc_binding_matches(labels: (bool, bool), owner: bool) -> bool {
    labels.0 && labels.1 && owner
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_pvc_storage_identity_rule(identity, storage, result)))]
pub fn native_pvc_storage_identity_matches(identity: bool, storage: bool) -> bool {
    identity && storage
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_pvc_controller_reference_rule(api, kind, role, result)))]
pub fn native_pvc_controller_reference(api: &str, kind: &str, role: Option<bool>) -> bool {
    api == "agents.x-k8s.io/v1beta1" && kind == "Sandbox" && role == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_pvc_first_controller_rule(owners@, result)))]
pub fn native_pvc_first_controller(owners: &[(&str, &str, Option<bool>)]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= owners.len(), native_pvc_no_controller_before(owners@, index as int),
        decreases owners.len() - index,
    ))]
    while index < owners.len() {
        let (api, kind, role) = owners[index];
        if native_pvc_controller_reference(api, kind, role) {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_pvc_owner_uid_rule(observed, recorded, result)))]
pub fn native_pvc_owner_uid_matches(observed: Option<&str>, recorded: &str) -> bool {
    matches!(observed, Some(value) if value == recorded)
}
