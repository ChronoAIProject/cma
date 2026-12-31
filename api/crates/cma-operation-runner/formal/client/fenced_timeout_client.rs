use cma_operation_runner::fenced_timeout::*;
use cma_sandbox_domain::lease::OpExecPhase;
use vstd::prelude::*;

verus! {

pub fn check_rollback_phase(phase: OpExecPhase) {
    let fencing = rollback_phase(OpExecPhase::FencingRollback);
    assert(fencing); // checks rollback_phase_result with check_rollback_phase in fenced_timeout::rollback_phase_admits_fencing_only
    let executing = rollback_phase(OpExecPhase::Executing);
    assert(!executing);
    let permitted = rollback_phase(phase);
    assert(permitted <==> phase is FencingRollback);
}

} // verus!
