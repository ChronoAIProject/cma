#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("diagnostic_keys_spec.rs");

/// Keep the public binding key format for both compute and retained volumes.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures physical_binding_key_rule(cluster, namespace, compute, pod_uid, volume_uid, volume_tag, result@)
))]
pub fn physical_binding_key(
    cluster: &str,
    namespace: &str,
    compute: bool,
    pod_uid: Option<&str>,
    volume_uid: &str,
    volume_tag: &str,
) -> String {
    let mut key = cluster.to_owned();
    key.push(':');
    key.push_str(namespace);
    key.push(':');
    if compute {
        key.push_str("pod:");
        if let Some(uid) = pod_uid {
            key.push_str(uid);
        }
    } else {
        key.push_str(volume_tag);
        key.push(':');
        key.push_str(volume_uid);
    }
    key
}

/// The diagnostics collection shares its control table with other records.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures diagnostic_key_rule(physical, result@)
))]
pub fn diagnostic_key(physical: &str) -> String {
    let mut key = "diagnostic:".to_owned();
    key.push_str(physical);
    key
}
