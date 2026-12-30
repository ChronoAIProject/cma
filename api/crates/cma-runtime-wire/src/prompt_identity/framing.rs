use super::PromptIdentity;
use crate::byte_sink::digest_hex;
use crate::byte_sink::{append_u64, field_u64, ByteSink};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("framing_imports_spec.rs");

// Rule — Append the namespaced conversation field followed by the two unsigned numeric fields in order.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures prompt_identity_encoding(old(sink).written(), final(sink).written(), conversation_id.spec_bytes(), runtime_generation, turn_sequence),
))]
pub fn encode_prompt_identity(
    sink: &mut impl ByteSink,
    conversation_id: &str,
    runtime_generation: u64,
    turn_sequence: u64,
) {
    sink.append(b"cma-native-prompt-v1\0");
    field_u64(sink, conversation_id);
    append_u64(sink, runtime_generation);
    append_u64(sink, turn_sequence);
}

// Rule — Prefix the complete lowercase digest with the retained prompt namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prompt_digest_text_rule(bytes@, &result)))]
pub fn prompt_identity_from_digest(bytes: &[u8; 32]) -> PromptIdentity {
    let hex = digest_hex(bytes);
    let mut text = "cma-prompt-v1-".to_owned();
    text.push_str(&hex);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("cma-prompt-v1-");
        assert(text@.skip(14) =~= hex@);
    }
    PromptIdentity(text)
}
