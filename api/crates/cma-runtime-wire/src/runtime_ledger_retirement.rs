use crate::byte_sink::{field_u64, ByteSink};
use sha2::{Digest, Sha256};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_ledger_retirement_spec.rs");

pub const LEDGER_RETIREMENT_SNAPSHOT_FORMAT: &str = "runtime-ledger-retirement-observation-v1";
pub const MAX_LEDGER_RETIREMENT_RESOURCES: usize = 16_384;
pub const MAX_LEDGER_RETIREMENT_SNAPSHOT_BYTES: usize = 4 * 1024 * 1024;

mod retirement_encoding {
    use super::*;
    // Rule — Prefix the Agent ID with the exact agent discriminator and retirement domain.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_retired_agent_rule(old(sink).written(), final(sink).written(), agent@)))]
    pub fn encode_retired_agent(agent: &str, sink: &mut impl ByteSink) {
        sink.append(b"chrono.runtime.ledger.retirement.v1\0");
        field_u64(sink, "agent");
        field_u64(sink, agent);
    }

    // Rule — Prefix the exact workspace and worktree names with the worktree discriminator and retirement domain.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_retired_worktree_rule(old(sink).written(), final(sink).written(), workspace@, name@)))]
    pub fn encode_retired_worktree(workspace: &str, name: &str, sink: &mut impl ByteSink) {
        sink.append(b"chrono.runtime.ledger.retirement.v1\0");
        field_u64(sink, "worktree");
        field_u64(sink, workspace);
        field_u64(sink, name);
    }
}

pub(crate) use retirement_encoding::{encode_retired_agent, encode_retired_worktree};

// formal: core — Hash the verified Agent key frame using sha2. | runtime_ledger_retirement::retirement_encoding::encode_retired_agent
pub fn ledger_retired_agent_key(agent: &str) -> String {
    let mut hash = Sha256::new();
    encode_retired_agent(agent, &mut hash);
    crate::byte_sink::hex_digest(&hash.finalize().into())
}

// formal: core — Hash the verified Worktree key frame using sha2. | runtime_ledger_retirement::retirement_encoding::encode_retired_worktree
pub fn ledger_retired_worktree_key(workspace: &str, name: &str) -> String {
    let mut hash = Sha256::new();
    encode_retired_worktree(workspace, name, &mut hash);
    crate::byte_sink::hex_digest(&hash.finalize().into())
}
