use crate::RuntimeOutputSource;
use serde::{Deserialize, Serialize};
pub const SEAL_VERSION: u32 = 1;
/// A disjoint version prevents any older consumer from interpreting a refusal
/// to accept input as proof of execution.
pub const UNWRITTEN_VERSION: u32 = 2;
pub const MAX_SEAL_BYTES: usize = 4_096;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stale_turn_image_exports_spec.rs");

/// Keep a single released digest valid when adding qualified runtime variants.
// formal: blocked — Require every comma-delimited component to pass the exact lexical image rule. | library conversion | The entry validator is checked but the split and all-entry composition are unproved.
pub fn valid_image_digests(images: &str) -> bool {
    images.split(',').all(image_digest::digest_entry)
}

// formal: blocked — Compare the exact suffix after the last at-sign with every comma-delimited entry. | library conversion | Exact splitting and membership are unproved.
pub fn image_is_qualified(images: &str, observed: &str) -> bool {
    let digest = observed
        .rsplit_once('@')
        .map_or(observed, |(_, value)| value);
    images.split(',').any(|image| image == digest)
}
mod image_digest {
    #[cfg(verus_keep_ghost)]
    use vstd::prelude::*;
    #[cfg(verus_keep_ghost)]
    include!("stale_turn_image_spec.rs");

    // Rule — Require the sha256 prefix and exactly 64 lowercase ASCII hexadecimal bytes.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures result == image_digest_entry_rule(entry.spec_bytes()),
    ))]
    pub fn digest_entry(entry: &str) -> bool {
        let bytes = entry.as_bytes();
        if bytes.len() != 71
            || bytes[0] != b's'
            || bytes[1] != b'h'
            || bytes[2] != b'a'
            || bytes[3] != b'2'
            || bytes[4] != b'5'
            || bytes[5] != b'6'
            || bytes[6] != b':'
        {
            return false;
        }
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant bytes@ == entry.spec_bytes(), bytes.len() == 71,
                bytes@.take(7) =~= image_digest_prefix(),
                forall |i: int| 7 <= i < index ==> {
                    let byte = #[trigger] bytes@[i];
                    b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
                },
        ))]
        for index in 7..bytes.len() {
            let byte = bytes[index];
            if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte) {
                return false;
            }
        }
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "position", rename_all = "snake_case", deny_unknown_fields)]
pub enum SealedOutput {
    Empty { stream_id: String },
    Through { source: RuntimeOutputSource },
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StaleTurnHold {
    #[error("the producer seal is unsupported")]
    Unsupported,
    #[error("the producer has not proved a final output boundary")]
    Unconfirmed,
    #[error("a canonical result is available through the existing recorder")]
    CanonicalResult,
}
