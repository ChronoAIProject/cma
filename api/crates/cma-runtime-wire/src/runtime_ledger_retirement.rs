use sha2::{Digest, Sha256};
pub const LEDGER_RETIREMENT_SNAPSHOT_FORMAT: &str = "runtime-ledger-retirement-observation-v1";
pub const MAX_LEDGER_RETIREMENT_RESOURCES: usize = 16_384;
pub const MAX_LEDGER_RETIREMENT_SNAPSHOT_BYTES: usize = 4 * 1024 * 1024;
/// Length-prefix every component; separators in names cannot alias another key.
// formal: blocked — Encode the exact domain, field order, lengths and tags used by this wire digest. | wire encoding | Encoding, arithmetic and the library digest boundary have no complete checked contract.
fn key(parts: &[&str]) -> String {
    let mut digest = Sha256::new();
    digest.update(b"chrono.runtime.ledger.retirement.v1\0");
    for part in parts {
        digest.update((part.len() as u64).to_be_bytes());
        digest.update(part.as_bytes());
    }
    format!("{:x}", digest.finalize())
}

// formal: blocked — Encode the exact domain, field order, lengths and tags used by this wire digest. | wire encoding | Encoding, arithmetic and the library digest boundary have no complete checked contract.
pub fn ledger_retired_agent_key(agent: &str) -> String {
    key(&["agent", agent])
}

// formal: blocked — Encode the exact domain, field order, lengths and tags used by this wire digest. | wire encoding | Encoding, arithmetic and the library digest boundary have no complete checked contract.
pub fn ledger_retired_worktree_key(workspace: &str, name: &str) -> String {
    key(&["worktree", workspace, name])
}
