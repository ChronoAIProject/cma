use cma_sandbox_domain::background_checkpoint_records::{
    background_checkpoint_phase, SandboxBackgroundCheckpointProgress,
};
use vstd::prelude::*;

verus! {

pub fn check_background_checkpoint_phase(progress: &SandboxBackgroundCheckpointProgress) {
    let label = background_checkpoint_phase(progress);
    assert(progress.cancelled ==> label@ == "cancelled"@); // checks background_checkpoint_phase_rule with background_checkpoint_phase_client::check_background_checkpoint_phase in background_checkpoint_progress::public_phase_preserves_retained_precedence
    assert(!progress.cancelled && progress.published ==> label@ == "saved"@);

    let conflicting = SandboxBackgroundCheckpointProgress {
        snapshot: None, view: None, job: None, uploaded: None, cancelled: true, published: true,
    };
    let empty = SandboxBackgroundCheckpointProgress {
        snapshot: None, view: None, job: None, uploaded: None, cancelled: false, published: false,
    };
    let stopped = background_checkpoint_phase(&conflicting);
    let capturing = background_checkpoint_phase(&empty);
    assert(stopped@ == "cancelled"@ && capturing@ == "capturing"@);
}

} // verus!
