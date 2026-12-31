//! Exact provider runtime identity evidence.

use cma_sandbox_contract::runtime::RuntimeLifecycle;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("hosted_identity_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HostedRuntimeIdentity<'a> {
    pub handle: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
    pub image: &'a str,
    pub spec: &'a str,
    pub contract: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HostedRuntimeMismatch {
    Handle,
    Sandbox,
    Generation,
    Image,
    Spec,
    Contract,
    Lifecycle,
}

// Rule — Return the first differing runtime field, then require a running lifecycle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hosted_runtime_identity_rule(observed, expected, lifecycle, result)))]
pub fn hosted_runtime_mismatch(
    observed: HostedRuntimeIdentity<'_>,
    expected: HostedRuntimeIdentity<'_>,
    lifecycle: &RuntimeLifecycle,
) -> Option<HostedRuntimeMismatch> {
    use HostedRuntimeMismatch::*;

    if observed.handle != expected.handle {
        Some(Handle)
    } else if observed.sandbox != expected.sandbox {
        Some(Sandbox)
    } else if observed.generation != expected.generation {
        Some(Generation)
    } else if observed.image != expected.image {
        Some(Image)
    } else if observed.spec != expected.spec {
        Some(Spec)
    } else if observed.contract != expected.contract {
        Some(Contract)
    } else if !lifecycle.is_running() {
        Some(Lifecycle)
    } else {
        None
    }
}


// Rule — Preserve the exact diagnostic label assigned to each identity mismatch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hosted_identity_label_rule(mismatch, result)))]
pub fn hosted_identity_label(mismatch: HostedRuntimeMismatch) -> &'static str {
    match mismatch {
        HostedRuntimeMismatch::Handle => "handle",
        HostedRuntimeMismatch::Sandbox => "sandbox",
        HostedRuntimeMismatch::Generation => "generation",
        HostedRuntimeMismatch::Image => "image",
        HostedRuntimeMismatch::Spec => "spec",
        HostedRuntimeMismatch::Contract => "contract",
        HostedRuntimeMismatch::Lifecycle => "lifecycle",
    }
}
