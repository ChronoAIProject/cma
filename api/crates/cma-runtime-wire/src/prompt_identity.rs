use sha2::{Digest as _, Sha256};
mod framing;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prompt_identity_spec.rs");

/// Exact native prompt correlation, reproducible from an already admitted turn.
/// It does not grant authority or authorize another submission of that turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PromptIdentity(String);

impl PromptIdentity {
    // formal: blocked — Hash the exact prompt frame and render the namespaced identity. | sha2 | Sha256 supplies the digest. The framing and name construction have checked contracts. | prompt_identity::retained_request_identity_digests_match_literal_fixtures
    pub fn new(conversation_id: &str, runtime_generation: u64, turn_sequence: u64) -> Self {
        let mut digest = Sha256::new();
        framing::encode_prompt_identity(
            &mut digest,
            conversation_id,
            runtime_generation,
            turn_sequence,
        );
        framing::prompt_identity_from_digest(&digest.finalize().into())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl PromptIdentity {
    // Rule — Borrow the exact stored prompt identity text.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures prompt_identity_view_rule(prompt_identity_text(self), result@),
    ))]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Parse only identities emitted by this adapter. JSON-RPC response IDs
    /// are otherwise opaque and must never be interpreted as prompt results.
    // Rule — Accept the exact namespace and 64 ASCII hex digits of either case, and retain the input text.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures prompt_identity_parse_rule(value, result),
    ))]
    pub fn parse(value: &str) -> Option<Self> {
        let bytes = value.as_bytes();
        let prefix = "cma-prompt-v1-".as_bytes();
        if bytes.len() < prefix.len() {
            return None;
        }

        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                bytes@ == value.spec_bytes(),
                prefix@ == "cma-prompt-v1-".spec_bytes(),
                prefix.len() <= bytes.len(),
                forall |i: int| 0 <= i < index ==> #[trigger] bytes@[i] == prefix@[i],
        ))]
        for index in 0..prefix.len() {
            if bytes[index] != prefix[index] {
                return None;
            }
        }

        if bytes.len() - prefix.len() != 64 {
            return None;
        }

        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                bytes@ == value.spec_bytes(),
                prefix@ == "cma-prompt-v1-".spec_bytes(),
                bytes.len() == prefix.len() + 64,
                forall |i: int| 0 <= i < index ==> {
                    let byte = #[trigger] bytes@[i];
                    if i < prefix@.len() { byte == prefix@[i] } else { prompt_identity_ascii_hex(byte) }
                },
        ))]
        for index in prefix.len()..bytes.len() {
            let byte = bytes[index];
            if !(byte.is_ascii_digit()
                || (b'a'..=b'f').contains(&byte)
                || (b'A'..=b'F').contains(&byte))
            {
                return None;
            }
        }
        Some(Self(value.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::PromptIdentity;

    #[test]
    fn parser_accepts_only_adapter_prompt_namespace() {
        let identity = PromptIdentity::new("conversation", 4, 9);
        assert_eq!(
            PromptIdentity::parse(identity.as_str()),
            Some(identity.clone())
        );
        assert!(PromptIdentity::parse("initialize").is_none());
        assert!(PromptIdentity::parse("cma-prompt-v1-abc").is_none());
        assert!(PromptIdentity::parse(&format!("{}x", identity.as_str())).is_none());
    }
}
