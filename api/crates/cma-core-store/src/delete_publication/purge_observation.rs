//! Resolve the observed Home before considering a retained Agent purge receipt.

use super::claim_terminal::{claimed_delete_terminal, DeleteTerminalAction, DeleteTerminalRead};
use super::{delete_purge_matches, PurgeAuthority, PurgeReceipt, PurgeRequest};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("purge_observation_spec.rs");

// Rule — Read the snapshot Home only when the purge provides provenance and the Sandbox retains its runtime binding.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures
    purge_home_source_result(provenance, binding, home, source),
))]
pub fn purge_home_source<'a, P, B, H>(
    provenance: Option<P>,
    binding: Option<B>,
    home: Option<&'a H>,
) -> Option<&'a H> {
    if provenance.is_some() && binding.is_some() {
        home
    } else {
        None
    }
}

// Rule — Only the exact observed Home identity can authorize a purge receipt on either publication entry.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    purge_observed_receipt_result(authority, home, request, receipt, allowed),
))]
pub fn purge_observed_receipt<'a, E>(
    authority: PurgeAuthority<'a>,
    home: Option<Result<&'a str, E>>,
    request: PurgeRequest<'a>,
    receipt: PurgeReceipt<'a>,
    claimed: bool,
) -> bool {
    let identity = match home {
        Some(Ok(identity)) => Some(identity),
        None | Some(Err(_)) => None,
    };
    let authority = PurgeAuthority {
        home: identity,
        ..authority
    };
    if claimed {
        matches!(
            claimed_delete_terminal(DeleteTerminalRead::Purged {
                authority,
                request,
                receipt,
            }),
            DeleteTerminalAction::EncodeFinality
        )
    } else {
        delete_purge_matches(authority, request, receipt)
    }
}
