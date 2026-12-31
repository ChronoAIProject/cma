use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_authority_spec.rs");

/// Readers ship before any writer. Once present, provider submissions must name
/// this exact generation before resolving a transport conversation alias.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BindingGenerationGuard {
    pub generation: u64,
    pub operation_id: String,
}

impl BindingGenerationGuard {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_generation_guard_rule(self, generation, result)))]
    pub fn valid(&self, generation: u64) -> bool {
        let bytes = self.operation_id.as_str().as_bytes();
        if self.generation != generation
            || bytes.len() != 70
            || bytes[0] != b'b'
            || bytes[1] != b'p'
            || bytes[2] != b'r'
            || bytes[3] != b'e'
            || bytes[4] != b'p'
            || bytes[5] != b'_'
        {
            return false;
        }

        let mut index = 6;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant self.generation == generation,
                bytes@ == vstd::utf8::encode_utf8(self.operation_id@),
                binding_preparation_header(bytes@),
                6 <= index <= bytes.len(),
                forall|i: int| 6 <= i < index ==> binding_preparation_digit(#[trigger] bytes@[i]),
            decreases bytes.len() - index,
        ))]
        while index < bytes.len() {
            let byte = bytes[index];
            if !byte.is_ascii_digit() && !matches!(byte, b'a'..=b'f') {
                return false;
            }
            index += 1;
        }
        true
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConversationResetFormat {
    V1,
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "ConversationResetFormat",
    rename = "ConversationResetFormat",
    rename_all = "snake_case"
)]
enum ConversationResetFormatWire {
    V1,
}

impl Serialize for ConversationResetFormat {
    // formal: no decision — Serialize the original Serde enum tag.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ConversationResetFormatWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for ConversationResetFormat {
    // formal: no decision — Decode the original Serde enum tag.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        ConversationResetFormatWire::deserialize(deserializer)
    }
}
