//! Validate initialization evidence against the current attempt and Workspace.

pub mod attempt;
pub mod displacement;
pub mod native_pin;
pub mod parent;

use cma_operation::outcome::{self, Evidence};
pub use cma_operation::outcome::{
    construction_input, initialization_publication, Outcome, Publication,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("workspace_spec.rs");

/// Identity carried by the request, a success receipt, or a discard.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct Attempt<'a> {
    pub operation_id: &'a str,
    pub workspace_id: &'a str,
    pub name: &'a str,
    pub authority_fence: u64,
}

/// Source selection in the request being acknowledged.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum Source<'a> {
    Snapshot { reference: Option<&'a str> },
    PublicSnapshot { commit: &'a str },
    Other,
}

/// The request identity and current Workspace fields the receipt must name.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct Initialization<'a> {
    pub request: Attempt<'a>,
    pub workspace_id: &'a str,
    pub name: &'a str,
    pub path: &'a str,
    pub source: Source<'a>,
    pub command_count: usize,
}

/// Evidence for one completed setup command in its returned order.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct Command<'a> {
    pub index: u32,
    pub exit_code: i32,
    pub stdout_sha256: &'a str,
    pub stderr_sha256: &'a str,
}

/// Fields returned by a successful initialization response.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct Receipt<'a> {
    pub attempt: Attempt<'a>,
    pub path: &'a str,
    pub resolved_commit: &'a str,
    pub source_commit: Option<&'a str>,
    pub commands: &'a [Command<'a>],
}

/// The observed response. A stale authority error is separate from a success
/// response carrying an invalid authority fence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum Reply<'a> {
    Stale,
    Discard(Attempt<'a>),
    Receipt(Receipt<'a>),
    Unavailable,
}

// Rule — Confirm a discard only for the exact request. Complete only for an exact, valid receipt; retain stale, invalid, and unavailable outcomes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initialization_result(expected, reply, result)))]
pub fn classify_initialization(expected: Initialization<'_>, reply: Reply<'_>) -> Outcome {
    let evidence = match reply {
        Reply::Stale => Evidence::Stale,
        Reply::Discard(proof) => Evidence::Discard {
            confirmed: same_attempt(expected.request, proof),
        },
        Reply::Receipt(receipt) => Evidence::Receipt {
            valid: same_attempt(expected.request, receipt.attempt)
                && receipt.attempt.workspace_id == expected.workspace_id
                && receipt.attempt.name == expected.name
                && receipt.path == expected.path
                && valid_hex(receipt.resolved_commit, true)
                && matches_source(expected.source, receipt.source_commit)
                && valid_commands(expected.command_count, receipt.commands),
        },
        Reply::Unavailable => Evidence::Unavailable,
    };
    outcome::classify(evidence)
}

pub(crate) mod rules;
use rules::{matches_source, same_attempt, valid_commands};
pub(crate) use rules::{same_ascii_case, valid_hex};

pub mod runtime;

pub mod displacement;

pub mod native_pin;
