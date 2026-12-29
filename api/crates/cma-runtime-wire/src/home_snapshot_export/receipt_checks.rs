#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receipt_checks_spec.rs");

// Rule — Require the bound request digest and epoch, resumed writers.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == snapshot_export_header_rule(
    observed_request, expected_request, observed_epoch, expected_epoch, resumed
)))]
pub fn snapshot_export_header_matches(
    observed_request: &str,
    expected_request: &str,
    observed_epoch: u64,
    expected_epoch: u64,
    resumed: bool,
) -> bool {
    observed_request == expected_request && observed_epoch == expected_epoch && resumed
}

// Rule — Admit nonempty export archives of at most 17 GiB.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == snapshot_archive_size_rule(archive_bytes)))]
pub fn snapshot_archive_size_valid(archive_bytes: u64) -> bool {
    archive_bytes != 0 && archive_bytes <= 17 * 1024 * 1024 * 1024
}

// Rule — An archive reference consists only of the fixed prefix, the exact digest and the fixed extension.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == snapshot_archive_reference_rule(reference@, digest@)))]
pub fn snapshot_archive_reference_matches(reference: &[u8], digest: &[u8]) -> bool {
    let prefix = [b'h', b'o', b'm', b'e', b'-'];
    let suffix = [b'.', b'c', b'm', b'a'];
    let framing_bytes = prefix.len() + suffix.len();
    if reference.len() < framing_bytes || reference.len() - framing_bytes != digest.len() {
        return false;
    }
    let suffix_index = reference.len() - suffix.len();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost expected = prefix@ + digest@ + suffix@; }

    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant reference@.len() == digest@.len() + 9,
            expected == prefix@ + digest@ + suffix@,
            suffix_index == reference@.len() - 4,
            prefix@ == seq![b'h', b'o', b'm', b'e', b'-'],
            suffix@ == seq![b'.', b'c', b'm', b'a'],
            forall |i: int| 0 <= i < index ==> #[trigger] reference@[i] == expected[i],
    ))]
    for index in 0..reference.len() {
        let wanted = if index < prefix.len() {
            prefix[index]
        } else if index < suffix_index {
            digest[index - prefix.len()]
        } else {
            suffix[index - suffix_index]
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(wanted == expected[index as int]); }
        if reference[index] != wanted {
            return false;
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(reference@ =~= expected); }
    true
}
