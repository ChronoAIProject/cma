// Export the production rules only to proof clients.
pub mod proofs {
    pub use super::authority::*;
    pub use super::registry::{active_catalog, active_key, catalog_order, catalog_row, compare_keys, failure_tag, key_name, key_owner, scope_includes_key, scope_tag};
    pub use super::digest::*;
    pub use super::state::{duration_parts, exact_duration_parts};
    pub use super::rules::*;
    pub use super::snapshot::{advance_revision, construct_revision, digest_view, digest_view_rule, revision_number_value};
    use super::{FailurePolicy, Scope};
    use vstd::prelude::*;

    verus! {

    pub open spec fn typed_scope_tag(scope: Scope, tag: &'static str) -> bool {
        tag@ == if scope is EventGateway { "event_gateway"@ } else { "agent_manager"@ }
    }

    pub open spec fn typed_failure_tag(failure: FailurePolicy, tag: &'static str) -> bool {
        tag@ == if failure is DenyNewWhenStale { "deny_new_when_stale"@ } else { "hold_last_valid"@ }
    }

    }
}
