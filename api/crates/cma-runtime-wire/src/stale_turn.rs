use crate::RuntimeOutputSource;
use serde::{Deserialize, Serialize};
pub const SEAL_VERSION: u32 = 1;
/// A disjoint version prevents any older consumer from interpreting a refusal
/// to accept input as proof of execution.
pub const UNWRITTEN_VERSION: u32 = 2;
pub const MAX_SEAL_BYTES: usize = 4_096;

/// Keep a single released digest valid when adding qualified runtime variants.
pub fn valid_image_digests(images: &str) -> bool {
    images.split(',').all(|digest| {
        digest
            .strip_prefix("sha256:")
            .is_some_and(crate::runtime_ledger_maintenance::valid_sha256)
    })
}

pub fn image_is_qualified(images: &str, observed: &str) -> bool {
    let digest = observed
        .rsplit_once('@')
        .map_or(observed, |(_, value)| value);
    images.split(',').any(|image| image == digest)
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
