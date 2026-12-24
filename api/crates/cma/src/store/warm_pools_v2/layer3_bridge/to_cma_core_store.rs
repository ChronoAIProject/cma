//! Definitions that move to `cma-core-store`.

pub(super) const CLAIM_NAME_PREFIX: &str = "cma-claim-";

/// Normalizes a 48-hex `DeterministicKeyTree::pool_claim_name` (or an already
/// prefixed label) into the full Kubernetes `SandboxClaim` DNS label.
pub(crate) fn normalize_k8s_claim_name(raw: &str) -> String {
    if raw.starts_with(CLAIM_NAME_PREFIX) {
        raw.to_owned()
    } else {
        format!("{CLAIM_NAME_PREFIX}{raw}")
    }
}
