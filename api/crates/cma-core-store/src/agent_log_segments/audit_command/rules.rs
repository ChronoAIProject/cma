#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use runtime_proofs::*;

mod runtime_proofs {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($step:tt)*) => {};
    }
    pub(super) use proof;
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    RunUnit,
    Cancel,
    Install,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const AUDIT_PREFIX: [u8; 18] = [
    b'-', b'-', b'a', b'g', b'e', b'n', b't', b'-', b'l', b'o', b'g', b'-', b'a', b'u', b'd', b'i',
    b't', b'-',
];

/// The outer CLI only claims the original Agent log audit prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures agent_log_audit_prefix_rule(argument@, result),
))]
pub fn has_audit_prefix(argument: &[u8]) -> bool {
    let prefix = &AUDIT_PREFIX;
    if argument.len() < prefix.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix.len() <= argument.len(), prefix@ == AUDIT_PREFIX@,
            forall|i: int| 0 <= i < index ==> #[trigger] argument@[i] == prefix@[i],
        decreases prefix.len() - index,
    ))]
    while index < prefix.len() {
        if argument[index] != prefix[index] {
            proof! {
                assert(argument@.take(prefix.len() as int)[index as int] != prefix@[index as int]);
                assert(agent_log_audit_prefix_rule(argument@, false));
            }
            return false;
        }
        index += 1;
    }
    true
}

/// Resolve an exact original audit action spelling.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures agent_log_audit_action_rule(flag@, result),
))]
pub fn action(flag: &str) -> Option<Action> {
    if flag == "--agent-log-audit-unit" {
        Some(Action::RunUnit)
    } else if flag == "--agent-log-audit-cancel" {
        Some(Action::Cancel)
    } else if flag == "--agent-log-audit-install" {
        Some(Action::Install)
    } else {
        None
    }
}

/// Require a single bounded literal identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures agent_log_audit_identifier_rule(value@, maximum, result),
))]
pub fn identifier(value: &str, maximum: usize) -> bool {
    if value.as_bytes().is_empty()
        || value.as_bytes().len() > maximum
        || value.as_bytes()[0] == b'-'
        || value == "*"
    {
        return false;
    }
    !value.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == invalid_scalar(c)))]
        |c: char| c.is_whitespace() || c < '\u{20}' || ('\u{7f}'..='\u{9f}').contains(&c),
    )
}

/// The three operands have distinct positions and different identifier limits.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures agent_log_audit_operands_rule(arguments@, result),
))]
pub fn operands<T>(arguments: &[T]) -> Option<(&T, &T, &T)> {
    if arguments.len() != 3 {
        return None;
    }
    Some((&arguments[0], &arguments[1], &arguments[2]))
}
