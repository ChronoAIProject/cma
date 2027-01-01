use crate::runtime_startup_policy::image_matching::image_bytes_match_at_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn home_snapshot_view_suffix(digest: Seq<u8>, volume: Seq<u8>, matched: int) -> bool {
    forall |i: int| 0 <= i < matched ==> #[trigger] volume[9 + i] == digest[i]
}

#[verifier::prophetic]
pub open spec fn home_snapshot_view_rule<'a, F: FnOnce(&'a str) -> bool>(
    digest: &str,
    expected: &str,
    volume: &str,
    source: &str,
    generation: &'a str,
    valid_generation: F,
    result: bool,
) -> bool {
    let digest_bytes = digest.spec_bytes();
    let volume_bytes = volume.spec_bytes();
    let prefix = seq![99u8, 109, 97, 45, 118, 105, 101, 119, 45];
    if digest@ == expected@ && volume@ != source@
        && digest_bytes.len() >= 52 && volume_bytes.len() == 61
        && image_bytes_match_at_rule(volume_bytes, 0, prefix)
        && home_snapshot_view_suffix(digest_bytes, volume_bytes, 52)
        && generation.spec_bytes().len() <= 253
    {
        valid_generation.ensures((generation,), result)
    } else {
        !result
    }
}

#[verifier::prophetic]
pub open spec fn snapshot_view_has_one_answer<'a, F: FnOnce(&'a str) -> bool>(
    digest: &str, expected: &str, volume: &str, source: &str, generation: &'a str, validate: F,
) -> bool {
    let digest_bytes = digest.spec_bytes();
    let name_bytes = volume.spec_bytes();
    let prefix = seq![99u8, 109, 97, 45, 118, 105, 101, 119, 45];
    digest@ == expected@ && volume@ != source@
        && digest_bytes.len() >= 52 && name_bytes.len() == 61
        && image_bytes_match_at_rule(name_bytes, 0, prefix)
        && home_snapshot_view_suffix(digest_bytes, name_bytes, 52)
        && generation.spec_bytes().len() <= 253
        ==> crate::home_snapshot::checks::snapshot_text_has_one_answer(generation, validate)
}

}
