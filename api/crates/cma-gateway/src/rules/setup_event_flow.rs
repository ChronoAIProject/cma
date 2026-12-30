//! Route fresh events and retained Bot setup continuations.
use super::{audit::field_matches, provider_keys::key_name_field};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("setup_event_flow_spec.rs");

mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    pub(super) use proof;
}
#[allow(unused_imports)]
use proof_annotations::*;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_continuation_reference_rule(reference@, result)))]
pub fn setup_continuation_reference(reference: &[u8]) -> bool {
    #[allow(
        clippy::byte_char_slices,
        reason = "Verus compares the literal prefix bytes"
    )]
    let prefix: &[u8] = &[b'c', b'm', b'a', b'1', b'.', b'c', b'o', b'n', b't', b'.'];
    proof! { assert(prefix@ =~= seq![b'c', b'm', b'a', b'1', b'.', b'c', b'o', b'n', b't', b'.']); }
    key_name_field(reference, 0, prefix).is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures continuation_binding_rule(linked, requested, configured, result)))]
pub fn continuation_binding_matches(linked: &str, requested: &str, configured: &str) -> bool {
    field_matches(Some(linked), Some(requested)) && field_matches(Some(requested), Some(configured))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ContinuationRoute<'a> {
    pub generation: u64,
    pub agent: &'a str,
    pub worktree: &'a str,
    pub conversation: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures continuation_route_rule(current, retained, result)))]
pub fn continuation_route_matches(
    current: ContinuationRoute<'_>,
    retained: ContinuationRoute<'_>,
) -> bool {
    current.generation == retained.generation
        && field_matches(Some(current.agent), Some(retained.agent))
        && field_matches(Some(current.worktree), Some(retained.worktree))
        && field_matches(Some(current.conversation), Some(retained.conversation))
}
