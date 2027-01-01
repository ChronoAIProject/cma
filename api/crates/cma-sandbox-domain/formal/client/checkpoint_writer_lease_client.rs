use cma_sandbox_domain::checkpoint_capture_records::{equal_prefix, strict_byte_order, CheckpointCaptureWork};
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_checkpoint_work_due(work: &CheckpointCaptureWork) {
    let due = work.is_due(work.ready_at.as_str());
    let empty = CheckpointCaptureWork { ready_at: "b".to_owned(), next_fence: 1, attempts: 0, lease: None };
    let earlier = empty.is_due("a");
    let exact = empty.is_due("b");
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        is_ascii_spec_bytes("a");
        is_ascii_spec_bytes("b");
        let a = "a".spec_bytes();
        let b = "b".spec_bytes();
        assert(a =~= seq![b'a']);
        assert(b =~= seq![b'b']);
        assert(equal_prefix(a, b, 0));
        assert(a[0] < b[0]);
        assert(strict_byte_order(a, b));
        assert(!strict_byte_order(b, b));
    }
    assert(!earlier && exact && (work.lease is None ==> due)); // checks checkpoint_work_due_rule with checkpoint_writer_lease_client::check_checkpoint_work_due in checkpoint_capture_preservation::checkpoint_writer_lease_uses_exact_expiry_and_retries
}

pub fn check_checkpoint_work_owner(work: &CheckpointCaptureWork, holder: &str, fence: u64) {
    let owns = work.owns(holder, fence);
    assert(owns ==> work.lease is Some && work.lease->0.fence == fence); // checks checkpoint_work_owner_rule with checkpoint_writer_lease_client::check_checkpoint_work_owner in checkpoint_capture_preservation::checkpoint_writer_lease_uses_exact_expiry_and_retries
    assert(owns ==> work.lease->0.holder@ == holder@);
    assert(work.lease is Some && work.lease->0.holder@ == holder@ && work.lease->0.fence == fence ==> owns);
}

pub fn check_checkpoint_work_claim(work: &mut CheckpointCaptureWork, holder: String, now: &str, expiry: String) {
    let ghost fence = work.next_fence;
    let ghost attempts = work.attempts;
    let ghost name = holder@;
    let ghost expiration = expiry@;
    let result = work.claim(holder, now, expiry);
    assert(result is Ok ==> work.next_fence as int == fence as int + 1); // checks checkpoint_work_claim_rule with checkpoint_writer_lease_client::check_checkpoint_work_claim in checkpoint_capture_preservation::checkpoint_writer_lease_uses_exact_expiry_and_retries
    assert(result is Ok ==> work.attempts == attempts && work.lease is Some);
    assert(result is Ok ==> work.lease->0.fence == fence && work.lease->0.holder@ == name && work.lease->0.expires_at@ == expiration);
    assert(result is Err ==> work.next_fence == fence && work.attempts == attempts);
}

pub fn check_checkpoint_work_retry(work: &mut CheckpointCaptureWork, holder: &str, fence: u64, ready: String) {
    let ghost attempts = work.attempts;
    let ghost next_fence = work.next_fence;
    let ghost old_ready = work.ready_at@;
    let ghost new_ready = ready@;
    let result = work.retry(holder, fence, ready);
    assert(result is Ok ==> work.attempts as int == attempts as int + 1); // checks checkpoint_work_retry_rule with checkpoint_writer_lease_client::check_checkpoint_work_retry in checkpoint_capture_preservation::checkpoint_writer_lease_uses_exact_expiry_and_retries
    assert(result is Ok ==> work.lease is None && work.ready_at@ == new_ready);
    assert(result is Err ==> work.attempts == attempts && work.ready_at@ == old_ready);
    assert(work.next_fence == next_fence);
}

} // verus!
