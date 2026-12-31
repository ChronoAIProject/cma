use cma_sandbox_domain::checkpoint_capture_records::{
    checkpoint_writer_can_renew, strict_byte_order, SandboxCheckpointCapturePhase,
};
use cma_sandbox_domain::provision::SandboxWorkLease;
use cma_sandbox_domain::status::SandboxStatus;
use cma_types::clock::utc_text_result;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_writer_expiry_boundary(
    lease: &SandboxWorkLease, current_expiry: &str, replacement: &str, Ghost(parsed): Ghost<u64>,
)
    requires
        current_expiry.spec_bytes() == encode_utf8(lease.expires_at@),
        strict_byte_order(current_expiry.spec_bytes(), replacement.spec_bytes()),
        utc_text_result(replacement, Some(parsed)),
{
    let after_expiry = checkpoint_writer_can_renew(
        SandboxStatus::Active, SandboxCheckpointCapturePhase::Capture,
        current_expiry, lease, current_expiry, replacement,
    );
    let paused = checkpoint_writer_can_renew(
        SandboxStatus::Paused, SandboxCheckpointCapturePhase::Capture,
        current_expiry, lease, current_expiry, replacement,
    );
    assert(!after_expiry && !paused); // checks checkpoint_writer_renewal_rule with checkpoint_writer_renewal_client::check_writer_expiry_boundary in checkpoint_capture_preservation::checkpoint_renewal_refuses_at_expiry_and_requires_later_valid_time
}

} // verus!
