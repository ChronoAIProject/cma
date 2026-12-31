use cma_core_store::agent_log_segments::active_proof::frame::checksum_frame;
use vstd::prelude::*;

verus! {

fn checksum_carries_the_original_head_leaves_and_signed_revision() {
    let head = [43u8, 71u8];
    let leaves = [10u8];
    let frame = checksum_frame(&head, 258, &leaves);
    assert(frame.domain@.len() == 30 && frame.domain@[0] == 99 && frame.domain@[29] == 0 // checks active_certificate_frame_rule with checksum_carries_the_original_head_leaves_and_signed_revision in active_certificate_frame::checksum_frame_preserves_the_domain_head_revision_and_leaves
        && frame.encoded_head@.len() == 2 && frame.encoded_head@[0] == 43 && frame.encoded_head@[1] == 71
        && frame.leaves@.len() == 1 && frame.leaves@[0] == 10
        && frame.signed_revision@[0] == 0 && frame.signed_revision@[6] == 1 && frame.signed_revision@[7] == 2);
}

fn checksum_encodes_the_entire_signed_width() {
    let frame = checksum_frame(&[], -1, &[]);
    assert(frame.signed_revision@ == seq![255u8,255u8,255u8,255u8,255u8,255u8,255u8,255u8]);
}

}
