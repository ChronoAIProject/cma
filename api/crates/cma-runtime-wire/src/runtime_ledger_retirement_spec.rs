pub mod retirement_proofs { pub use super::retirement_encoding::*; }

use crate::byte_sink::framed_u64;
use vstd::utf8::encode_utf8;
verus! {
pub open spec fn retirement_digest_valid(value: String) -> bool {
    crate::runtime_ledger_maintenance::ledger_hex_sha256_rule(encode_utf8(value@))
}

pub open spec fn retirement_digest_less(previous: String, value: String) -> bool {
    crate::runtime_ledger_collection::bytes_less(encode_utf8(previous@), encode_utf8(value@))
}

pub open spec fn retirement_digest_order(values: Seq<String>) -> bool {
    &&& values.len() <= 16_384
    &&& forall |i: int| 0 <= i < values.len() ==> retirement_digest_valid(#[trigger] values[i])
    &&& forall |i: int| 0 < i < values.len() ==> retirement_digest_less(values[i - 1], #[trigger] values[i])
}

pub open spec fn retired_agent_bytes(agent: Seq<char>) -> Seq<u8> {
    b"chrono.runtime.ledger.retirement.v1\0"@ + framed_u64(encode_utf8("agent"@)) + framed_u64(encode_utf8(agent))
}
pub open spec fn retired_worktree_bytes(workspace: Seq<char>, name: Seq<char>) -> Seq<u8> {
    b"chrono.runtime.ledger.retirement.v1\0"@ + framed_u64(encode_utf8("worktree"@)) + framed_u64(encode_utf8(workspace)) + framed_u64(encode_utf8(name))
}
pub open spec fn encode_retired_agent_rule(before: Seq<u8>, after: Seq<u8>, agent: Seq<char>) -> bool { after =~= before + retired_agent_bytes(agent) }
pub open spec fn encode_retired_worktree_rule(before: Seq<u8>, after: Seq<u8>, workspace: Seq<char>, name: Seq<char>) -> bool { after =~= before + retired_worktree_bytes(workspace, name) }
}
