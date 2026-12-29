/// Access to the internal rule and its production implementation for Verus clients.
pub mod checked {
    pub use super::effect_journal::{
        effect_journal_result_rule, effect_journal_validation, effect_journals_match,
        same_effect_journal, validate_effect_journal,
    };
    pub use super::identity::bytes::{
        digest, key_digest_bytes, key_digest_bytes_result, key_id_bytes, key_id_bytes_result,
        opaque_id,
    };
    pub use super::rules::*;
    pub use super::sender::decisions::*;
    pub use super::sender::original_key::*;
}
