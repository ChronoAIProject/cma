pub use prepared_pass::prepared_pass_merge;
pub use released_runtime::pinned_image_rule;
pub use runtime_pointer::{digest_bytes_rule, digest_identifier};
pub use selection::{cache_selection, effective_replica_count};
pub use warm_pool::{
    custody_change, deadline_budget, effect_input, lease_custody, lease_expiration, lease_identity,
    nonempty_value, optional_lease_copy, sha256_text, signed_successor, signed_value, target_validation,
};

// Expose the existing private helpers to verification clients.
pub mod checked {
    pub use super::runtime_image::{digest_bytes, pinned_image};
    pub use super::warm_pool::checked::*;
}
