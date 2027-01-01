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

// Rule — Authorize a positive attempt with an immutable image in the original export-job grammar.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == home_snapshot_job_request_rule(attempt, parts),
))]
pub fn job_request_authorized(attempt: u64, parts: Option<(&[u8], &[u8])>) -> bool {
    let Some((repository, digest)) = parts else {
        return false;
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(parts == Some((repository, digest)));
    }
    if attempt == 0 || repository.len() == 0 || repository.len() > 512 || digest.len() != 64 {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            parts == Some((repository, digest)),
            index <= repository.len(),
            forall|i: int| 0 <= i < index ==> export_repository_byte(#[trigger] repository@[i]),
        decreases repository.len() - index,
    ))]
    while index < repository.len() {
        let byte = repository[index];
        if !matches!(byte, b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'.' | b'/' | b'-' | b'_' | b':') {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!export_repository_byte(repository@[index as int]));
                assert(!home_snapshot_job_request_rule(attempt, parts)) by {
                    if home_snapshot_job_request_rule(attempt, parts) {
                        let original = parts.unwrap().0;
                        assert(original@ == repository@);
                        assert(0 <= (index as int) < original@.len());
                        assert(export_repository_byte(original@[index as int]));
                        assert(export_repository_byte(repository@[index as int]));
                    }
                };
            }
            return false;
        }
        index += 1;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            parts == Some((repository, digest)),
            index <= digest.len(),
            forall|i: int| 0 <= i < repository.len() ==> export_repository_byte(#[trigger] repository@[i]),
            forall|i: int| 0 <= i < index ==> export_digest_byte(#[trigger] digest@[i]),
        decreases digest.len() - index,
    ))]
    while index < digest.len() {
        let byte = digest[index];
        if !matches!(byte, b'0'..=b'9' | b'a'..=b'f') {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!export_digest_byte(digest@[index as int]));
                assert(!home_snapshot_job_request_rule(attempt, parts)) by {
                    if home_snapshot_job_request_rule(attempt, parts) {
                        let original = parts.unwrap().1;
                        assert(original@ == digest@);
                        assert(0 <= (index as int) < original@.len());
                        assert(export_digest_byte(original@[index as int]));
                        assert(export_digest_byte(digest@[index as int]));
                    }
                };
            }
            return false;
        }
        index += 1;
    }

    true
}
