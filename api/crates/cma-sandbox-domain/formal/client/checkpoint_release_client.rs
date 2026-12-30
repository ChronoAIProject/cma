use cma_sandbox_domain::checkpoint_capture_records::{
    CheckpointCaptureWork, SandboxCheckpointCapture, SandboxCheckpointCapturePhase,
};
use cma_sandbox_domain::provision::SandboxWorkLease;
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::SandboxModelError;
use cma_types::clock::checked::timestamp;
use vstd::prelude::*;
use vstd::string::{is_ascii, is_ascii_spec_bytes, StringSliceAdditionalSpecFns};
use vstd::utf8::encode_utf8;

verus! {

pub fn check_live_writer_claim() {
    let unclaimed = CheckpointCaptureWork {
        ready_at: String::new(), next_fence: 1, attempts: 0, lease: None,
    };
    let empty = unclaimed.writer_claim_is_live("member", 1, 0);
    let current = CheckpointCaptureWork {
        ready_at: String::new(), next_fence: 2, attempts: 0,
        lease: Some(SandboxWorkLease {
            holder: "member".to_owned(), fence: 1, expires_at: "1970-01-01T00:00:02Z".to_owned(),
        }),
    };
    let mismatch = current.writer_claim_is_live("member", 2, 0);
    assert(!empty && !mismatch); // checks checkpoint_writer_claim_live_rule with checkpoint_release_client::check_live_writer_claim in checkpoint_capture_preservation::checkpoint_claim_requires_exact_custody_before_expiry
}

pub fn check_writer_resume(capture: &mut SandboxCheckpointCapture, holder: &str, fence: u64, at: String) {
    let ghost old_fence = capture.work.next_fence;
    let ghost old_phase = capture.phase;
    let ghost old_attempts = capture.work.attempts;
    let ghost old_ready = capture.work.ready_at@;
    let ghost requested = at@;
    let result = capture.begin_writer_resume(holder, fence, at);
    assert(result is Ok ==> capture.work.attempts == 0); // checks checkpoint_writer_resume_rule with checkpoint_release_client::check_writer_resume in checkpoint_capture_preservation::writer_resume_releases_only_the_admitted_claim
    assert(result is Ok ==> capture.phase is ResumeWriters && capture.work.ready_at@ == requested && capture.work.lease is None);
    assert(result is Err ==> capture.phase == old_phase && capture.work.attempts == old_attempts && capture.work.ready_at@ == old_ready);
    assert(capture.work.next_fence == old_fence);
}

pub fn check_writer_expiry() {
    let expiry = "1970-01-01T00:00:02Z".to_owned();
    proof {
        reveal_strlit("1970-01-01T00:00:02Z");
        let bytes = seq![b'1', b'9', b'7', b'0', b'-', b'0', b'1', b'-', b'0', b'1',
            b'T', b'0', b'0', b':', b'0', b'0', b':', b'0', b'2', b'Z'];
        let literal = "1970-01-01T00:00:02Z";
        assert(is_ascii(literal));
        is_ascii_spec_bytes(literal);
        assert forall |i: int| 0 <= i < bytes.len() implies literal.spec_bytes()[i] == #[trigger] bytes[i] by {
            assert(literal.spec_bytes()[i] == literal@[i] as u8);
        }
        assert(literal.spec_bytes() =~= bytes);
        assert(encode_utf8(expiry@) =~= bytes);
        assert(timestamp(bytes, Some(2)));
    }
    let work = CheckpointCaptureWork {
        ready_at: String::new(), next_fence: 2, attempts: 0,
        lease: Some(SandboxWorkLease { holder: "member".to_owned(), fence: 1, expires_at: expiry }),
    };
    proof {
        assert(timestamp(encode_utf8(work.lease->0.expires_at@), Some(2)));
        assert(exists |expiry: u64| #[trigger] timestamp(
            encode_utf8(work.lease->0.expires_at@), Some(expiry),
        ) && 1 < expiry);
    }
    let before_expiry = work.writer_claim_is_live("member", 1, 1);
    let at_expiry = work.writer_claim_is_live("member", 1, 2);
    assert(before_expiry && !at_expiry);
}

pub fn check_writer_resume_custody(runtime: RuntimeBinding) {
    let mut capture = SandboxCheckpointCapture {
        capture_id: "capture".to_owned(), started_at: String::new(), runtime, checkpoint_epoch: 7,
        phase: SandboxCheckpointCapturePhase::Capture,
        work: CheckpointCaptureWork {
            ready_at: "previous".to_owned(), next_fence: 4, attempts: 2,
            lease: Some(SandboxWorkLease {
                holder: "member".to_owned(), fence: 3, expires_at: String::new(),
            }),
        },
    };
    let refused = capture.begin_writer_resume("member", 2, "requested".to_owned());
    assert(match refused {
        Err(SandboxModelError::InvalidValue { field }) => field@ == "sandbox.checkpoint_capture"@,
        _ => false,
    });
    assert(capture.phase is Capture && capture.work.attempts == 2);
    let released = capture.begin_writer_resume("member", 3, "requested".to_owned());
    assert(released is Ok && capture.phase is ResumeWriters && capture.work.lease is None);
    assert(capture.work.ready_at@ == "requested"@ && capture.work.attempts == 0);
    assert(capture.capture_id@ == "capture"@ && capture.checkpoint_epoch == 7 && capture.work.next_fence == 4);
}

} // verus!
