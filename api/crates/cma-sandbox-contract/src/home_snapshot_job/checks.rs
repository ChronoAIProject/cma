use crate::runtime_startup_policy::image_matching::image_bytes_match_at;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checks_spec.rs");

// Rule — Require the complete job digest, the Pod named by its digest prefix and the original generation policy.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires snapshot_job_has_one_answer(digest, expected, pod, generation, valid_generation),
    ensures home_snapshot_job_receipt_rule(digest, expected, pod, generation, valid_generation, result),
))]
pub fn check_receipt<'a, F: FnOnce(&'a str) -> bool>(
    digest: &str,
    expected: &str,
    pod: &str,
    generation: &'a str,
    valid_generation: F,
) -> bool {
    if digest != expected {
        return false;
    }

    let digest_bytes = digest.as_bytes();
    let pod_bytes = pod.as_bytes();
    let prefix = [
        b'c', b'm', b'a', b'-', b'e', b'x', b'p', b'o', b'r', b't', b'-',
    ];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(prefix@ =~= seq![99u8, 109, 97, 45, 101, 120, 112, 111, 114, 116, 45]);
    }
    if digest_bytes.len() < 48
        || pod_bytes.len() != prefix.len() + 48
        || !image_bytes_match_at(pod_bytes, 0, &prefix)
    {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= 48,
            digest_bytes@ == digest.spec_bytes(),
            pod_bytes@ == pod.spec_bytes(),
            digest_bytes.len() >= 48,
            pod_bytes.len() == 59,
            home_snapshot_job_suffix(digest_bytes@, pod_bytes@, index as int),
        decreases 48 - index,
    ))]
    while index < 48 {
        if pod_bytes[11 + index] != digest_bytes[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(pod_bytes@[11 + index as int] != digest_bytes@[index as int]);
                assert(!home_snapshot_job_suffix(digest_bytes@, pod_bytes@, 48)) by {
                    if home_snapshot_job_suffix(digest_bytes@, pod_bytes@, 48) {
                        assert(pod_bytes@[11 + index as int] == digest_bytes@[index as int]);
                    }
                };
            }
            return false;
        }
        index += 1;
    }

    generation.as_bytes().len() <= 253 && valid_generation(generation)
}
