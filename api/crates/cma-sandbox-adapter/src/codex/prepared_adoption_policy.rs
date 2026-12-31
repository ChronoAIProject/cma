use cma_runtime_wire::provider_finality::{digest, identifier};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_adoption_policy_spec.rs");

// Rule — A prepared identity is one complete normal Unix path component.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures codex_prepared_component_rule(value, allowed)))]
pub fn prepared_component(value: &str) -> bool {
    identifier(value)
        && value != "."
        && value != ".."
        && value.as_bytes().iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == (*byte != b'/')))]
            |byte| *byte != b'/',
        )
}

// Rule — Permit preparation only for the current operation and exact resource components.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures codex_prepared_request_rule(fence, operation, agent, workspace, worktree, allowed)
))]
pub fn prepared_request_allowed(
    fence: u64,
    operation: &str,
    agent: &str,
    workspace: &str,
    worktree: &str,
) -> bool {
    fence != 0
        && digest(operation)
        && prepared_component(agent)
        && prepared_component(workspace)
        && prepared_component(worktree)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedAdoptionIdentity<'a> {
    pub fence: u64,
    pub operation: &'a str,
    pub conversation: &'a str,
    pub agent: &'a str,
    pub home: &'a str,
    pub worktree: &'a str,
}

// Rule — The provider acknowledgement must name the exact issued resources and a live stream.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures codex_prepared_readback_rule(expected, observed, stream, allowed)
))]
pub fn prepared_readback_allowed(
    expected: PreparedAdoptionIdentity<'_>,
    observed: PreparedAdoptionIdentity<'_>,
    stream: u128,
) -> bool {
    observed.fence == expected.fence
        && observed.operation == expected.operation
        && observed.conversation == expected.conversation
        && stream != 0
        && observed.agent == expected.agent
        && observed.home == expected.home
        && observed.worktree == expected.worktree
}

// Rule — Require the original worktree name between cma/ and a 64-byte lowercase digest.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures codex_prepared_branch_rule(name_text.spec_bytes(), branch_text.spec_bytes(), allowed)
))]
pub fn prepared_branch_allowed(name_text: &str, branch_text: &str) -> bool {
    let name = name_text.as_bytes();
    let branch = branch_text.as_bytes();
    let Some(total) = name.len().checked_add(69) else { return false };
    if branch.len() != total
        || branch[0] != b'c' || branch[1] != b'm' || branch[2] != b'a' || branch[3] != b'/'
        || branch[name.len() + 4] != b'-'
    {
        return false;
    }

    let mut position = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            branch.len() == name.len() + 69,
            name@ == name_text.spec_bytes(), branch@ == branch_text.spec_bytes(),
            position <= name.len(),
            branch@[0] == b'c', branch@[1] == b'm', branch@[2] == b'a', branch@[3] == b'/',
            branch@[name.len() + 4] == b'-',
            forall |i: int| 0 <= i < position ==> #[trigger] branch@[4 + i] == name@[i],
        decreases name.len() - position,
    ))]
    while position < name.len() {
        if branch[4 + position] != name[position] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let i = position as int;
                assert(0 <= i < name@.len());
                assert(branch@[4 + i] != name@[i]);
                assert(!(forall |j: int| 0 <= j < name@.len()
                    ==> #[trigger] branch@[4 + j] == name@[j]));
            }
            return false;
        }
        position += 1;
    }

    let start = name.len() + 5;
    let mut position = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            branch.len() == name.len() + 69,
            name@ == name_text.spec_bytes(), branch@ == branch_text.spec_bytes(),
            start == name.len() + 5,
            start <= position <= branch.len(),
            branch@[0] == b'c', branch@[1] == b'm', branch@[2] == b'a', branch@[3] == b'/',
            branch@[name.len() + 4] == b'-',
            forall |i: int| 0 <= i < name.len() ==> #[trigger] branch@[4 + i] == name@[i],
            forall |i: int| start <= i < position ==> codex_lower_hex_byte(#[trigger] branch@[i]),
        decreases branch.len() - position,
    ))]
    while position < branch.len() {
        let byte = branch[position];
        if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let i = position as int;
                assert((start as int) <= i < branch@.len());
                assert(!codex_lower_hex_byte(branch@[i]));
                assert(!(forall |j: int| start <= j < branch@.len()
                    ==> codex_lower_hex_byte(#[trigger] branch@[j])));
            }
            return false;
        }
        position += 1;
    }
    true
}

// Rule — Observe a complete lowercase Git object name of one supported width.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures codex_prepared_commit_rule(value.spec_bytes(), allowed)))]
pub fn prepared_commit_allowed(value: &str) -> bool {
    let bytes = value.as_bytes();
    matches!(bytes.len(), 40 | 64)
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(accepted: bool => ensures accepted == codex_lower_hex_byte(*byte)))]
            |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
        )
}

// Rule — Return the exact prepared operation's evidence only after all custody checks succeed.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures codex_prepared_receipt_rule(expected, observed, stream, name, branch, commit, allowed)
))]
pub fn prepared_receipt_allowed(
    expected: PreparedAdoptionIdentity<'_>,
    observed: PreparedAdoptionIdentity<'_>,
    stream: u128,
    name: &str,
    branch: &str,
    commit: &str,
) -> bool {
    prepared_readback_allowed(expected, observed, stream)
        && prepared_branch_allowed(name, branch)
        && prepared_commit_allowed(commit)
}
