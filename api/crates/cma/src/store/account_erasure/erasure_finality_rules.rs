//! Completion decisions for Account provider and object cleanup.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("erasure_finality_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(acknowledged =>
    ensures account_issuer_revoke_rule(refusal, acknowledged),
))]
pub fn issuer_revoke_acknowledged(refusal: Option<u16>) -> bool {
    refusal == Some(404) || refusal == Some(409)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialStep {
    RetainSandbox,
    RevokeAndWait,
    Complete,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures account_credential_step_rule(clear, account_scope, action),
))]
pub fn credential_step(clear: bool, account_scope: bool) -> CredentialStep {
    match (clear, account_scope) {
        (false, _) => CredentialStep::RevokeAndWait,
        (true, true) => CredentialStep::Complete,
        (true, false) => CredentialStep::RetainSandbox,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ObjectPage<Cursor> {
    Objects,
    Continue(Cursor),
    Complete,
}

#[cfg_attr(verus_keep_ghost, verus_spec(page =>
    ensures account_object_page_rule(keys, next, page),
))]
pub fn object_page<Cursor>(keys: usize, next: Option<Cursor>) -> ObjectPage<Cursor> {
    if keys != 0 {
        return ObjectPage::Objects;
    }
    match next {
        Some(cursor) => ObjectPage::Continue(cursor),
        None => ObjectPage::Complete,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures account_object_delete_rule(supported, allowed),
))]
pub fn object_delete_allowed(supported: bool) -> bool {
    supported
}

#[cfg_attr(verus_keep_ghost, verus_spec(total =>
    ensures account_gateway_total_rule(connections, channels, total),
))]
pub fn gateway_total(connections: u64, channels: u64) -> Option<u64> {
    connections.checked_add(channels)
}
