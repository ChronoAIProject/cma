use crate::provenance_backfill_rules::provenance_cursor_advances;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("connection_page_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ConnectionPageRow<'a> {
    pub scoped: bool,
    pub observed_sandbox: &'a str,
    pub routed_sandbox: &'a str,
}

/// Rule — Admit a bounded page only when every row is routed to its own
/// Sandbox and its optional continuation strictly advances in the same placement.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures connection_page_rule(rows@, limit, revision, previous, next, valid)))]
pub fn connection_page_valid(
    rows: &[ConnectionPageRow<'_>],
    limit: u16,
    revision: u64,
    previous: Option<&[u8]>,
    next: Option<(u64, &[u8])>,
) -> bool {
    if rows.len() > limit as usize {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= rows.len(),
        rows.len() <= limit,
        forall|i: int| 0 <= i < index ==> connection_row_in_scope(&rows@[i]),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = &rows[index];
        if !row.scoped || row.observed_sandbox != row.routed_sandbox {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!connection_row_in_scope(&rows@[index as int]));
                assert(exists|i: int| 0 <= i < rows@.len()
                    && !#[trigger] connection_row_in_scope(&rows@[i]));
            }
            return false;
        }
        index += 1;
    }
    let Some((next_revision, next_key)) = next else {
        return true;
    };
    if next_revision != revision {
        return false;
    }
    match previous {
        Some(previous) => provenance_cursor_advances(previous, next_key),
        None => true,
    }
}
