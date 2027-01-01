//! Whether a stored access event explains the stored Sandbox.
use crate::credential::{
    same_service_grant, service_scope_preserved, SandboxServiceGrant, SandboxServiceScopeRevision,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("replay_spec.rs");

/// The receipt that a replay gives beside the one that is stored in the event.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum AccessReceipt<'a> {
    Revised {
        actual: &'a SandboxServiceScopeRevision,
        stored: &'a SandboxServiceScopeRevision,
    },
    /// A replay that adds no service gives no grant.
    Granted {
        actual: Option<&'a SandboxServiceGrant>,
        stored: &'a SandboxServiceGrant,
    },
}

// Rule — A replay is accepted when it gives exactly the stored receipt and the stored Sandbox. A replay that adds no service explains no grant.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures access_replay_rule(receipt, same_record, accepted)))]
pub fn access_replay_accepted(receipt: AccessReceipt<'_>, same_record: bool) -> bool {
    let same_receipt = match receipt {
        AccessReceipt::Revised { actual, stored } => {
            service_scope_preserved(Some(actual), Some(stored))
        }
        AccessReceipt::Granted {
            actual: Some(actual),
            stored,
        } => same_service_grant(actual, stored),
        AccessReceipt::Granted { actual: None, .. } => false,
    };
    same_receipt && same_record
}
