//! Decisions on the original root and attachment identities observed by the owner.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("custody_rules_spec.rs");

/// Identity of the two attachment slots, observed only after a matching root.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attachments {
    TargetMissing,
    SourceMissing,
    Both { same: bool },
}

/// Exact mutation of the target reservation's existing attachment slot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retention {
    Refuse,
    Keep,
    Copy,
}

// Rule — A required attachment must be the exact original owner under the exact root.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures required_custody_rule(same_root, required_match, result)))]
pub fn required_custody(same_root: bool, required_match: Option<bool>) -> bool {
    same_root && required_match.unwrap_or(true)
}

// Rule — Exact ownership requires the same root and either two absent slots or the same attachment owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_custody_domain_rule(same_root, exact_attachment, result)))]
pub fn exact_custody_domain(same_root: bool, exact_attachment: bool) -> bool {
    same_root && exact_attachment
}

// Rule — Refuse a foreign root or attachment before transferring the exact source into an empty target slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_custody_action_rule(same_root, slots, result)))]
pub fn retained_custody_action(same_root: bool, slots: Attachments) -> Retention {
    if !same_root {
        return Retention::Refuse;
    }
    match slots {
        Attachments::TargetMissing => Retention::Copy,
        Attachments::SourceMissing | Attachments::Both { same: true } => Retention::Keep,
        Attachments::Both { same: false } => Retention::Refuse,
    }
}

// Rule — Transfer only between two unowned contexts or two observations of the same live scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_scope_transfer_rule(observed, result)))]
pub fn exact_scope_transfer(observed: Option<bool>) -> bool {
    observed == Some(true)
}

// Rule — Transfer the original scope for immutable sharing or refuse an unowned value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_for_sharing_rule(scope, result)))]
pub fn scope_for_sharing<S>(scope: Option<S>) -> Result<S, &'static str> {
    match scope {
        Some(owner) => Ok(owner),
        None => Err("unowned result sharing"),
    }
}

// Rule — Preserve the result variant, payload and original scope together.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attach_result_scope_rule(value, scope, result)))]
pub fn attach_result_scope<T, E, S>(
    value: Result<T, E>,
    scope: Option<S>,
) -> Result<(T, Option<S>), (E, Option<S>)> {
    match value {
        Ok(value) => Ok((value, scope)),
        Err(error) => Err((error, scope)),
    }
}

// Rule — Use the original scope when present and carry the exact future in either branch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inherit_scope_rule(scope, future, result)))]
pub fn inherit_scope<S, F>(scope: Option<S>, future: F) -> Result<(S, F), F> {
    match scope {
        Some(owner) => Ok((owner, future)),
        None => Err(future),
    }
}
