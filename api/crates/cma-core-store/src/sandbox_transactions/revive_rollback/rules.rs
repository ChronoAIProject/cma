//! Decide which Revive may be rolled back and what its Sandbox keeps.

use cma_operation_runner::fenced_timeout::OperationResource;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::OpExecPhase;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Rule — Only a Revive of the Sandbox itself that already fences its rollback is rolled back. Everything else belongs to another operation.
#[cfg_attr(verus_keep_ghost, verus_spec(rolls_back => ensures revive_rolls_back_rule(resource, kind, phase, rolls_back)))]
pub fn revive_rolls_back(
    resource: &OperationResource,
    kind: MajorOpKind,
    phase: OpExecPhase,
) -> bool {
    matches!(resource, OperationResource::Sandbox)
        && matches!(kind, MajorOpKind::ReviveSandbox)
        && matches!(phase, OpExecPhase::FencingRollback)
}

/// Rule — A Sandbox takes the generation of the rolled back Revive only when its credential was issued or may have been. That credential is then revoked under the same generation.
#[cfg_attr(verus_keep_ghost, verus_spec(taken => ensures spent_generation_rule(issued, generation, taken)))]
pub fn spent_generation<T>(issued: Option<&T>, generation: u64) -> Option<u64> {
    match issued {
        Some(_) => Some(generation),
        None => None,
    }
}
