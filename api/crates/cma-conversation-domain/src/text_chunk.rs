//! How a chunk of agent text joins the message that is being assembled.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("text_chunk_spec.rs");

// Rule — A chunk with another message identity ends the assembled message, if that has any text.
#[cfg_attr(verus_keep_ghost, verus_spec(ends =>
    ensures ended_message_rule(assembled, same_message, ends),
))]
pub fn chunk_ends_message(assembled: usize, same_message: bool) -> bool {
    assembled > 0 && !same_message
}

// Rule — A message has evidence of its prompt only when every one of its chunks has it.
#[cfg_attr(verus_keep_ghost, verus_spec(evidence =>
    ensures message_evidence_rule(assembled, held, chunk, evidence),
))]
pub fn message_has_evidence(assembled: usize, held: bool, chunk: bool) -> bool {
    (assembled == 0 || held) && chunk
}

// Rule — New text is published when the message is already published, or when incremental text begins with it. A chunk that adds nothing is never published.
#[cfg_attr(verus_keep_ghost, verus_spec(publishes =>
    ensures published_text_rule(before, after, published, incremental, publishes),
))]
pub fn chunk_is_published(before: usize, after: usize, published: bool, incremental: bool) -> bool {
    after > before && (published || (incremental && before == 0))
}
