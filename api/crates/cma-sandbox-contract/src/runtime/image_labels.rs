#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("image_labels_spec.rs");

/// The first unsupported version of a native pool image.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolImageLabelRefusal {
    RuntimeContract,
    BootstrapContract,
}

// Rule — Require both exact version labels, with the runtime contract refusal first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_image_label_rule(
    runtime, bootstrap, runtime_version, bootstrap_version, result
)))]
pub fn pool_image_label_refusal(
    runtime: Option<&str>,
    bootstrap: Option<&str>,
    runtime_version: &str,
    bootstrap_version: &str,
) -> Option<PoolImageLabelRefusal> {
    if runtime != Some(runtime_version) {
        Some(PoolImageLabelRefusal::RuntimeContract)
    } else if bootstrap != Some(bootstrap_version) {
        Some(PoolImageLabelRefusal::BootstrapContract)
    } else {
        None
    }
}
