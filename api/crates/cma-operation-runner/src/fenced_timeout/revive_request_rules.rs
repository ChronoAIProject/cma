//! Select the reaches for a retained successor before carrying its request.

use cma_types::ServiceId;

use super::revive_caller_rules::{retained_successor_bridge, scoped_reaches, RetainedSuccessor};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_request_rules_spec.rs");

// Rule — Preserve the complete adopted request and select the admitted generation and exact current access reaches.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires scope.is_none() ==> one_canonical_reaches_answer(canonical),
    ensures revive_successor_request_rule(&source, generation, scope, canonical, &result),
))]
pub fn revive_successor_request<Request, Canonical: FnOnce() -> Vec<String>>(
    source: Request,
    generation: u64,
    scope: Option<&[ServiceId]>,
    canonical: Canonical,
) -> RetainedSuccessor<Request> {
    let reaches = match scope {
        Some(services) => scoped_reaches(services),
        None => canonical(),
    };
    retained_successor_bridge(source, generation, reaches)
}
