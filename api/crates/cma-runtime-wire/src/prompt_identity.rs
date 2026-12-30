use sha2::{Digest as _, Sha256};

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
    // formal: blocked — Construct the message with its specified inputs and derived operation identity. | wire construction | Exact delegation and digest or operation identity construction are unproved.
    pub fn new(conversation_id: &str, runtime_generation: u64, turn_sequence: u64) -> Self {
        let mut digest = Sha256::new();
        digest.update(b"cma-native-prompt-v1\0");
        digest.update((conversation_id.len() as u64).to_be_bytes());
        digest.update(conversation_id.as_bytes());
        digest.update(runtime_generation.to_be_bytes());
        digest.update(turn_sequence.to_be_bytes());
        Self(format!("cma-prompt-v1-{:x}", digest.finalize()))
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
