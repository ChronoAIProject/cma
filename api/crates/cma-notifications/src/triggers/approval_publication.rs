//! Select the final outstanding approval requests in one committed publication batch.

use cma_types::content_digest::order::sort_entries;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("approval_publication_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalChange<'a> {
    Request(&'a str),
    Resolved(&'a str),
    Reset,
    Other,
}

// Rule — Keep every request with no later reset, replacement or resolution, retaining its exact position in key order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_publication_requests_rule(changes@, result@)))]
pub fn pending_publication_requests<'a>(changes: &[ApprovalChange<'a>]) -> Vec<(&'a str, usize)> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(selected@ =~= Seq::<(&str, usize)>::empty()); }
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= changes@.len(),
        selected@ == pending_publication_prefix(changes@, index as int),
        decreases changes@.len() - index,
    ))]
    while index < changes.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = selected@; }
        if let ApprovalChange::Request(key) = changes[index] {
            let mut later = index + 1;
            let mut pending = true;
            #[cfg_attr(verus_keep_ghost, verus_spec(invariant
                index < changes@.len(),
                index < later <= changes@.len(),
                changes@[index as int] == ApprovalChange::Request(key),
                selected@ == previous,
                pending <==> (forall |j: int| index < j < later ==>
                    !approval_change_supersedes(key, #[trigger] changes@[j])),
                decreases changes@.len() - later,
            ))]
            while later < changes.len() {
                let superseded = match changes[later] {
                    ApprovalChange::Request(next) | ApprovalChange::Resolved(next) => next == key,
                    ApprovalChange::Reset => true,
                    ApprovalChange::Other => false,
                };
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(superseded == approval_change_supersedes(key, changes@[later as int]));
                }
                pending = pending && !superseded;
                later += 1;
            }
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(later == changes@.len());
                assert(pending == outstanding_publication_request(changes@, index as int));
            }
            if pending {
                selected.push((key, index));
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(selected@ == match changes@[index as int] {
                ApprovalChange::Request(key) if outstanding_publication_request(changes@, index as int) =>
                    previous.push((key, index)),
                _ => previous,
            });
            assert(selected@ == pending_publication_prefix(changes@, index as int + 1));
        }
        index += 1;
    }
    sort_entries(selected.as_mut_slice());
    selected
}
