//! Decisions for an effect attempt under a fenced deadline.

use cma_sandbox_domain::lease::OpExecPhase;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("fenced_timeout_spec.rs");

// Rule — Only the fencing rollback phase admits rollback evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_phase_result(phase, result)))]
pub fn rollback_phase(phase: OpExecPhase) -> bool {
    matches!(phase, OpExecPhase::FencingRollback)
}
