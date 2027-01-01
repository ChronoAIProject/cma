//! When the data of a retired Sandbox may be removed.

use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("removal_rules_spec.rs");

// Rule — Only a Sandbox that this very operation has retired may be removed.
#[cfg_attr(verus_keep_ghost, verus_spec(done => ensures retirement_done_rule(lease, operation, status, done)))]
pub fn retirement_done(
    lease: Option<(MajorOpKind, &str)>,
    operation: &str,
    status: SandboxStatus,
) -> bool {
    match lease {
        Some((MajorOpKind::RetireSandbox, held)) => {
            held == operation && matches!(status, SandboxStatus::Retired)
        }
        _ => false,
    }
}

// Rule — At a given time the data of a retired Sandbox is kept until its deadline. Without a time the caller has answered for the deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(over => ensures retention_over_rule(now_ms, deadline_ms, over)))]
pub fn retention_over(now_ms: Option<i64>, deadline_ms: i64) -> bool {
    match now_ms {
        Some(now) => now >= deadline_ms,
        None => true,
    }
}

/// The retirement of one Sandbox by one operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetirementEnd<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub operation: &'a str,
    pub fence: u64,
}

// Rule — A commit without an answer stands only when the stored row is retired by the same operation, under the same fence and with the same deadline. The pair is the stored and the sent deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(stands => ensures retirement_confirmed_rule(status, stored, sent, deadlines, stands)))]
pub fn retirement_confirmed(
    status: SandboxStatus,
    stored: RetirementEnd<'_>,
    sent: RetirementEnd<'_>,
    deadlines: (Option<&str>, &str),
) -> bool {
    let same = stored.sandbox == sent.sandbox
        && stored.owner == sent.owner
        && stored.operation == sent.operation
        && stored.fence == sent.fence;
    match deadlines.0 {
        Some(deadline) => {
            same && matches!(status, SandboxStatus::Retired) && deadline == deadlines.1
        }
        None => false,
    }
}
