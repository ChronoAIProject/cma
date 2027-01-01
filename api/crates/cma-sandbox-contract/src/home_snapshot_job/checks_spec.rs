use crate::runtime_startup_policy::image_matching::image_bytes_match_at_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn home_snapshot_job_suffix(digest: Seq<u8>, pod: Seq<u8>, matched: int) -> bool {
    forall |i: int| 0 <= i < matched ==> #[trigger] pod[11 + i] == digest[i]
}

#[verifier::prophetic]
pub open spec fn home_snapshot_job_receipt_rule<'a, F: FnOnce(&'a str) -> bool>(
    digest: &str,
    expected: &str,
    pod: &str,
    generation: &'a str,
    valid_generation: F,
    result: bool,
) -> bool {
    let digest_bytes = digest.spec_bytes();
    let pod_bytes = pod.spec_bytes();
    let prefix = seq![99u8, 109, 97, 45, 101, 120, 112, 111, 114, 116, 45];
    if digest@ == expected@
        && digest_bytes.len() >= 48 && pod_bytes.len() == 59
        && image_bytes_match_at_rule(pod_bytes, 0, prefix)
        && home_snapshot_job_suffix(digest_bytes, pod_bytes, 48)
        && generation.spec_bytes().len() <= 253
    {
        valid_generation.ensures((generation,), result)
    } else {
        !result
    }
}

#[verifier::prophetic]
pub open spec fn snapshot_job_has_one_answer<'a, F: FnOnce(&'a str) -> bool>(
    digest: &str, expected: &str, pod: &str, generation: &'a str, validate: F,
) -> bool {
    let digest_bytes = digest.spec_bytes();
    let name_bytes = pod.spec_bytes();
    let prefix = seq![99u8, 109, 97, 45, 101, 120, 112, 111, 114, 116, 45];
    digest@ == expected@
        && digest_bytes.len() >= 48 && name_bytes.len() == 59
        && image_bytes_match_at_rule(name_bytes, 0, prefix)
        && home_snapshot_job_suffix(digest_bytes, name_bytes, 48)
        && generation.spec_bytes().len() <= 253
        ==> crate::home_snapshot::checks::snapshot_text_has_one_answer(generation, validate)
}

}
