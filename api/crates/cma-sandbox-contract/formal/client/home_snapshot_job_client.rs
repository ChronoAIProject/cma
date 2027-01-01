use cma_sandbox_contract::home_snapshot_job::checks::job_request_authorized;
use cma_sandbox_contract::home_snapshot_job::checks::check_receipt;
use cma_sandbox_contract::home_snapshot_job::checks::{snapshot_job_has_one_answer, home_snapshot_job_receipt_rule};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_snapshot_job_receipt(digest: &str, different_digest: &str, pod: &str, generation: &str)
    requires
        digest@ != different_digest@,
        digest.spec_bytes().len() >= 48,
        pod.spec_bytes().len() == 59,
        pod.spec_bytes().take(11) == seq![99u8, 109, 97, 45, 101, 120, 112, 111, 114, 116, 45],
        pod.spec_bytes().skip(11) == digest.spec_bytes().take(48),
        generation.spec_bytes().len() <= 253,
{
    proof {
        let prefix = seq![99u8, 109, 97, 45, 101, 120, 112, 111, 114, 116, 45];
        let reference = pod.spec_bytes();
        let digest_bytes = digest.spec_bytes();
        assert forall |i: int| 0 <= i < 11 implies reference[i] == #[trigger] prefix[i] by {
            assert(reference.take(11)[i] == reference[i]);
        };
        assert forall |i: int| 0 <= i < 48 implies #[trigger] reference[11 + i] == digest_bytes[i] by {
            assert(reference.skip(11)[i] == reference[11 + i]);
            assert(digest_bytes.take(48)[i] == digest_bytes[i]);
        };
    }
    let different = check_receipt(
        digest, different_digest, pod, generation,
        |_: &str| -> (valid: bool) ensures valid { true },
    );
    assert(!different); // checks home_snapshot_job_receipt_rule with check_snapshot_job_receipt in home_snapshot_job::export_job_receipt_keeps_the_full_digest_and_exact_pod_identity
    let original = check_receipt(
        digest, digest, pod, generation,
        |_: &str| -> (valid: bool) ensures valid { true },
    );
    assert(original);
}

#[verifier::prophetic]
proof fn home_snapshot_job_receipt_has_one_answer<'a, F: FnOnce(&'a str) -> bool>(
    digest: &str, expected: &str, pod: &str, generation: &'a str, valid_generation: F, one: bool, other: bool,
)
    requires
        snapshot_job_has_one_answer(digest, expected, pod, generation, valid_generation),
        home_snapshot_job_receipt_rule(digest, expected, pod, generation, valid_generation, one),
        home_snapshot_job_receipt_rule(digest, expected, pod, generation, valid_generation, other),
    ensures
        one == other,
{
}

pub fn check_no_export_without_a_positive_attempt<'a>(
    parts: Option<(&'a [u8], &'a [u8])>,
) {
    let actual = job_request_authorized(0, parts);
    assert(!actual); // checks home_snapshot_job_request_rule with check_no_export_without_a_positive_attempt in home_snapshot_job::job_attempt_requires_exact_image_authority
}

}
