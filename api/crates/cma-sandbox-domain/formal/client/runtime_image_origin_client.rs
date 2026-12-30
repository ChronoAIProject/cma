use cma_sandbox_domain::retained_runtime_migration::{
    runtime_image_origin_preserved, SandboxRuntimeImageOrigin,
};
use vstd::prelude::*;

verus! {

pub fn check_runtime_image_origin(
    current: Option<SandboxRuntimeImageOrigin>,
    next: Option<SandboxRuntimeImageOrigin>,
) {
    let equal = runtime_image_origin_preserved(current, next);
    assert(equal ==> current == next); // checks runtime_image_origin_equality_rule with runtime_image_origin_client::check_runtime_image_origin in runtime_image_origin::ordinary_save_keeps_exact_image_origin
    let absent = runtime_image_origin_preserved(None, None);
    let retained = runtime_image_origin_preserved(
        Some(SandboxRuntimeImageOrigin::ManagedMachine), Some(SandboxRuntimeImageOrigin::ManagedMachine),
    );
    let changed = runtime_image_origin_preserved(
        Some(SandboxRuntimeImageOrigin::ManagedMachine), Some(SandboxRuntimeImageOrigin::ManagedDesktop),
    );
    assert(absent && retained && !changed);
}

} // verus!
