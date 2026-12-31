//! The native output that a stored message checkpoint names, and the size of its encoding.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkpoint_output_spec.rs");

/// The last native output that a checkpoint holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckpointOutput<'a> {
    pub conversation_id: &'a str,
    /// The stream identity parses as a UUID.
    pub stream_id_valid: bool,
    pub cursor: u64,
    pub digest: &'a str,
}

// Rule — A stored digest is 64 hexadecimal characters, in upper or lower case.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures checkpoint_digest_rule(digest, valid)))]
pub fn checkpoint_digest_valid(digest: &str) -> bool {
    digest.as_bytes().len() == 64
        && !digest.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(other: bool =>
                ensures other == !checkpoint_hex(scalar),
            ))]
            |scalar: char| {
                !(scalar.is_ascii_digit()
                    || ('a'..='f').contains(&scalar)
                    || ('A'..='F').contains(&scalar))
            },
        )
}

// Rule — A checkpoint names no output, or an output of its own conversation with a valid stream, a position after zero and a valid digest.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures checkpoint_output_rule(conversation_id, output, valid)))]
pub fn checkpoint_output_valid(
    conversation_id: &str,
    output: Option<CheckpointOutput<'_>>,
) -> bool {
    match output {
        Some(output) => {
            output.conversation_id == conversation_id
                && output.stream_id_valid
                && output.cursor > 0
                && checkpoint_digest_valid(output.digest)
        }
        None => true,
    }
}

// Rule — A checkpoint is accepted only with a valid output and an encoding of at most 8 MiB. A wrong output is refused before anything is encoded.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires checkpoint_output_rule(conversation_id, output, true) ==> encoded_bytes.requires(()),
    ensures checkpoint_accepted_rule(conversation_id, output, encoded_bytes, accepted)
))]
pub fn checkpoint_accepted(
    conversation_id: &str,
    output: Option<CheckpointOutput<'_>>,
    encoded_bytes: impl FnOnce() -> Option<usize>,
) -> bool {
    checkpoint_output_valid(conversation_id, output)
        && match encoded_bytes() {
            Some(bytes) => bytes <= 8 * 1024 * 1024,
            None => false,
        }
}
