use crate::runtime_startup_policy::image_matching::image_bytes_match_at;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checks_spec.rs");

// Rule — Match the complete export digest, its exact view name and a separate source volume before accepting the generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires snapshot_view_has_one_answer(digest, expected, volume, source, generation, valid_generation),
    ensures home_snapshot_view_rule(digest, expected, volume, source, generation, valid_generation, result),
))]
pub fn check_receipt<'a, F: FnOnce(&'a str) -> bool>(
    digest: &str,
    expected: &str,
    volume: &str,
    source: &str,
    generation: &'a str,
    valid_generation: F,
) -> bool {
    if digest != expected || volume == source {
        return false;
    }

    let digest_bytes = digest.as_bytes();
    let volume_bytes = volume.as_bytes();
    let prefix = [b'c', b'm', b'a', b'-', b'v', b'i', b'e', b'w', b'-'];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(prefix@ =~= seq![99u8, 109, 97, 45, 118, 105, 101, 119, 45]);
    }
    if digest_bytes.len() < 52
        || volume_bytes.len() != prefix.len() + 52
        || !image_bytes_match_at(volume_bytes, 0, &prefix)
    {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= 52,
            digest_bytes@ == digest.spec_bytes(),
            volume_bytes@ == volume.spec_bytes(),
            digest_bytes.len() >= 52,
            volume_bytes.len() == 61,
            home_snapshot_view_suffix(digest_bytes@, volume_bytes@, index as int),
        decreases 52 - index,
    ))]
    while index < 52 {
        if volume_bytes[9 + index] != digest_bytes[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(volume_bytes@[9 + index as int] != digest_bytes@[index as int]);
                assert(!home_snapshot_view_suffix(digest_bytes@, volume_bytes@, 52)) by {
                    if home_snapshot_view_suffix(digest_bytes@, volume_bytes@, 52) {
                        assert(volume_bytes@[9 + index as int] == digest_bytes@[index as int]);
                    }
                };
            }
            return false;
        }
        index += 1;
    }

    generation.as_bytes().len() <= 253 && valid_generation(generation)
}
