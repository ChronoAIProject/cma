pub mod retirement_proofs { pub use super::retirement_encoding::*; }

use crate::byte_sink::framed_u64;
use vstd::utf8::encode_utf8;
verus! {
pub open spec fn retired_agent_bytes(agent: Seq<char>) -> Seq<u8> {
    b"chrono.runtime.ledger.retirement.v1\0"@ + framed_u64(encode_utf8("agent"@)) + framed_u64(encode_utf8(agent))
}
pub open spec fn retired_worktree_bytes(workspace: Seq<char>, name: Seq<char>) -> Seq<u8> {
    b"chrono.runtime.ledger.retirement.v1\0"@ + framed_u64(encode_utf8("worktree"@)) + framed_u64(encode_utf8(workspace)) + framed_u64(encode_utf8(name))
}
pub open spec fn encode_retired_agent_rule(before: Seq<u8>, after: Seq<u8>, agent: Seq<char>) -> bool { after =~= before + retired_agent_bytes(agent) }
pub open spec fn encode_retired_worktree_rule(before: Seq<u8>, after: Seq<u8>, workspace: Seq<char>, name: Seq<char>) -> bool { after =~= before + retired_worktree_bytes(workspace, name) }
}
