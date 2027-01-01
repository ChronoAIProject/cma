//! Compare retained settings replay authority before requesting any durable confirmation.

pub use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkerLease<'a> {
    pub holder: &'a str,
    pub fence: u64,
    pub expires_at: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RuntimeBinding<'a> {
    pub agent: &'a str,
    pub conversation: &'a str,
    pub generation: u64,
}

// Rule — The observed settings replay must use the complete original runtime binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_runtime_rule(expected, current, result)))]
pub fn replay_runtime(expected: RuntimeBinding<'_>, current: RuntimeBinding<'_>) -> bool {
    expected.agent == current.agent
        && expected.generation == current.generation
        && expected.conversation == current.conversation
}

// Rule — Confirm only a matching nonexpired worker lease. The bytes are compared as stored.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_lease_rule(holder, fence, at, lease, result)))]
pub fn replay_lease(holder: &str, fence: u64, at: &[u8], lease: Option<WorkerLease<'_>>) -> bool {
    let Some(observed) = lease else {
        return false;
    };
    if holder != observed.holder || fence != observed.fence {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= at.len(),
            index <= observed.expires_at.len(),
            lease == Some(observed),
            holder@ == observed.holder@,
            fence == observed.fence,
            forall|i: int| 0 <= i < index ==> #[trigger] at@[i] == observed.expires_at@[i],
        decreases at.len() - index,
    ))]
    while index < at.len() && index < observed.expires_at.len() {
        let left = at[index];
        let right = observed.expires_at[index];
        if left != right {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let left_bytes = at@;
                let right_bytes = observed.expires_at@;
                let difference = index as int;
                assert(same_prefix(left_bytes, right_bytes, difference));
                if left < right {
                    assert(earlier_byte(left_bytes, right_bytes, difference));
                    assert(lex_before(left_bytes, right_bytes));
                } else {
                    assert(!same_prefix(left_bytes, right_bytes, left_bytes.len() as int));
                    assert forall|i: int| !#[trigger] earlier_byte(left_bytes, right_bytes, i) by {
                        if i < difference {
                            if 0 <= i {
                                assert(left_bytes[i] == right_bytes[i]);
                            }
                        } else if difference < i {
                            assert(!same_prefix(left_bytes, right_bytes, i));
                        }
                    }
                    assert(!lex_before(left_bytes, right_bytes));
                }
                assert(replay_lease_rule(holder, fence, at, lease, left < right));
            }
            return left < right;
        }
        index += 1;
    }
    at.len() < observed.expires_at.len()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SettingFields<'a> {
    pub model: &'a str,
    pub effort: u8,
    pub permission: u8,
    pub prompt: Option<&'a str>,
}

// Rule — The retained setting value preserves the exact model, effort, permission and optional prompt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_settings_rule(expected, current, result)))]
pub fn replay_settings(expected: Option<SettingFields<'_>>, current: Option<SettingFields<'_>>) -> bool {
    let (expected, current) = match (expected, current) {
        (None, None) => return true,
        (Some(expected), Some(current)) => (expected, current),
        _ => return false,
    };
    expected.model == current.model
        && expected.effort == current.effort
        && expected.permission == current.permission
        && match (expected.prompt, current.prompt) {
            (Some(expected), Some(current)) => expected == current,
            (None, None) => true,
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReplayOperation {
    pub sequence: u64,
    pub generation: u64,
}

// Rule — The authenticated owner may confirm only the idle original operation at the original generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_operation_rule(owner_current, status, stop, settled, active, sequence, generation, operation, result)))]
pub fn replay_operation(
    owner_current: bool,
    status: AgentStatus,
    stop: bool,
    settled: bool,
    active: Option<u64>,
    sequence: u64,
    generation: u64,
    operation: Option<ReplayOperation>,
) -> bool {
    let Some(operation) = operation else { return false; };
    owner_current
        && matches!(status, AgentStatus::Ready)
        && !stop
        && settled
        && active.is_none()
        && sequence == operation.sequence
        && generation == operation.generation
}

// Rule — A setting write changes the prompt exactly when the retained optional strings differ.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures changed_system_prompt_rule(current, requested, result)))]
pub fn changed_system_prompt(current: Option<&str>, requested: Option<&str>) -> bool {
    match (current, requested) {
        (None, None) => false,
        (Some(current), Some(requested)) => current != requested,
        _ => true,
    }
}

// Rule — A system prompt is supported exactly when the resolved runtime reports support.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settings_prompt_support_rule(reply, result)))]
pub fn settings_prompt_support(reply: Option<bool>) -> bool {
    matches!(reply, Some(true))
}
