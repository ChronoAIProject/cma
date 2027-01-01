use cma::store::account_erasure::executor_checkpoint_rules::*;
use vstd::prelude::*;

verus! {

pub fn executor_checkpoint_reads_the_receipt_envelope(id: &str) {
    let query = checkpoint_read(id);
    assert(query.receipt.0@ == "_id"@ && query.receipt.1@ == id@ && query.revision_field@ == "receipt_revision"@ && query.payload_field@ == "checkpoint"@); // checks checkpoint_read_rule with executor_checkpoint_reads_the_receipt_envelope in store::account_erasure::executor::checkpoint::tests::executor_checkpoint_requires_a_predecessor
}

pub fn executor_checkpoint_refuses_current_foreign_or_malformed_progress(encoded: &str) {
    let missing = checkpoint_resume(None, 7);
    let exact = checkpoint_resume(Some((Some(6), Some(encoded))), 7);
    let same = checkpoint_resume(Some((Some(7), Some(encoded))), 7);
    let newer = checkpoint_resume(Some((Some(8), Some(encoded))), 7);
    let negative = checkpoint_resume(Some((Some(-1), Some(encoded))), 7);
    let missing_payload = checkpoint_resume(Some((Some(6), None)), 7);
    let ghost preserved = match exact {
        CheckpointResume::Decode(value) => value@ == encoded@,
        _ => false,
    };
    assert(missing is Empty && preserved && same is Unavailable && newer is Unavailable && negative is Unavailable && missing_payload is Unavailable); // checks checkpoint_resume_rule with executor_checkpoint_refuses_current_foreign_or_malformed_progress in store::account_erasure::executor::checkpoint::tests::executor_checkpoint_requires_a_predecessor
}

}
