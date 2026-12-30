//! Scope and cursor validation before opening a Workspace discovery cursor.

use cma_operation_runner::writer::{page, Page};
use cma_sandbox_domain::{
    ownership::PROTOCOL_VERSION,
    placement::{ScopedCursor, WorkScope},
};
use cma_types::MAX_PAGE_SIZE;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("discovery_spec.rs");

#[cfg(not(verus_keep_ghost))]
const _: () = assert!(MAX_PAGE_SIZE <= u16::MAX as u32);

// Rule — Check the actual cursor and scope with the shared page bound and protocol.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_workspace_page(scope, after, limit, result)))]
pub fn scoped_page<Key>(
    scope: &WorkScope<'_>,
    after: Option<&ScopedCursor<Key>>,
    limit: u16,
) -> Page {
    let revision = match after {
        Some(cursor) => Some(cursor.placement_revision),
        None => None,
    };
    page(
        limit,
        MAX_PAGE_SIZE as u16,
        scope,
        revision,
        PROTOCOL_VERSION,
    )
}
