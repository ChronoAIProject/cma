#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_connection_rules_spec.rs");

/// Rule — Keep every nonempty selected conversation at its original roster index.
/// An explicit stored conversation takes precedence over the receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_connection_targets_rule(members@, fallback, result@)))]
pub fn prepare_connection_targets<'a>(
    members: &[Option<&'a str>],
    fallback: &'a str,
) -> Vec<(usize, &'a str)> {
    let mut targets = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= members@.len(),
        targets@ == selected_connection_prefix(members@, fallback, index as nat),
        decreases members@.len() - index,
    ))]
    while index < members.len() {
        let conversation = match members[index] {
            Some(stored) => stored,
            None => fallback,
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(selected_connection_prefix, 2);
            assert(selected_connection_prefix(members@, fallback, index as nat + 1)
                == if conversation@.len() == 0 { targets@ } else { targets@.push((index, conversation)) });
        }
        if !conversation.is_empty() {
            targets.push((index, conversation));
        }
        index += 1;
    }
    targets
}

/// The published identity named by both the retained observation and the
/// prepared Agent target.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedConnectionIdentity<'a> {
    pub sandbox: &'a str,
    pub conversation: &'a str,
    pub generation: u64,
}

/// Rule — Only the original Sandbox and conversation generation may
/// reuse or reconnect a prepared receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures prepared_connection_identity_rule(observed, target, matches)))]
pub fn prepared_connection_identity_matches(
    observed: PreparedConnectionIdentity<'_>,
    target: PreparedConnectionIdentity<'_>,
) -> bool {
    observed.sandbox == target.sandbox
        && observed.conversation == target.conversation
        && observed.generation == target.generation
}

/// Rule — A later published fence takes precedence over the prepared receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(blocked => ensures prepared_connection_fence_rule(published, original, blocked)))]
pub fn prepared_connection_fenced(published: Option<u64>, original: u64) -> bool {
    matches!(published, Some(fence) if fence > original)
}
