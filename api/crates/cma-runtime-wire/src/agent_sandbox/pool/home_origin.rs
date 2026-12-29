use sha2::{Digest, Sha256};
/// Deterministic Warm Pool v2 `SandboxClaim` resource name (`cma-claim-<48-hex>`).
///
/// The 48-hex suffix is byte-for-byte identical to `WP-0`'s
/// `layer2_core::operation_keys::DeterministicKeyTree::pool_claim_name`
/// (length-framed SHA-256 with domain prefix `b"cma:v2:pool-claim:"`).
// formal: blocked — Keep ordered deployment, Sandbox and generation framing and use the first 48 lowercase hexadecimal characters. | wire encoding | Decimal, length and digest formatting are unproved.
pub fn v2_claim_name(deployment: &str, sandbox_id: &str, generation: u64) -> String {
    let generation = generation.to_string();
    let mut digest = Sha256::new();
    digest.update(b"cma:v2:pool-claim:");
    for part in [deployment, sandbox_id, generation.as_str()] {
        digest.update((part.len() as u64).to_be_bytes());
        digest.update(part.as_bytes());
    }
    let hex = format!("{:x}", digest.finalize());
    format!("cma-claim-{}", &hex[..48])
}
