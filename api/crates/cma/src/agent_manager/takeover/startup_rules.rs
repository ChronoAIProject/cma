use cma_sandbox_ops::revive_acquisition::startup_receiver_operation;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_rules_spec.rs");

/// Only a qualifying numbered operation can acquire a startup receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible =>
    ensures startup_receiver_candidate_rule(operation, eligible)
))]
pub fn startup_receiver_candidate(operation: Option<(bool, OpExecPhase, MajorOpKind)>) -> bool {
    match operation {
        Some((sandbox, phase, kind)) => startup_receiver_operation(sandbox, phase, kind),
        None => false,
    }
}
