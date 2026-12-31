use cma_sandbox_domain::checkpoint_capture_records::{live_checkpoint_capture, SandboxCheckpointCapture};
use vstd::prelude::*;

verus! {

pub fn check_live_checkpoint_capture(capture: &SandboxCheckpointCapture, holder: &str, fence: u64, at: &str) {
    let absent = live_checkpoint_capture(None, holder, fence, at);
    assert(absent is None); // checks live_checkpoint_capture_rule with checkpoint_claim_reader_client::check_live_checkpoint_capture in checkpoint_capture_preservation::checkpoint_reader_preserves_the_original_live_record
    let selected = live_checkpoint_capture(Some(capture), holder, fence, at);
    assert(selected is Some ==> selected->0 == capture);
    assert(selected is Some ==> capture.work.lease is Some && capture.work.lease->0.fence == fence
        && capture.work.lease->0.holder@ == holder@);
}

} // verus!
