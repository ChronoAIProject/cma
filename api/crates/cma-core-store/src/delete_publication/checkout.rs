//! Identity retained by an offline Delete after the checkout has been removed.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkout_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CheckoutIdentity<'a> {
    pub worktree: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub name: &'a str,
    pub path: &'a str,
    pub agent: Option<&'a str>,
}

/// Compare the original placement, path and Agent, including an absent Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures offline_checkout_identity_rule(saved, current, valid)))]
pub fn same_checkout_identity(saved: CheckoutIdentity<'_>, current: CheckoutIdentity<'_>) -> bool {
    saved.worktree == current.worktree
        && saved.workspace == current.workspace
        && saved.sandbox == current.sandbox
        && saved.owner == current.owner
        && saved.name == current.name
        && saved.path == current.path
        && saved.agent == current.agent
}
