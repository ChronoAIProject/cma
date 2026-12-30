//! Agent lifecycle admission and immutable machine image identity.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_admission_rules_spec.rs");

// Rule — Requesting Task Home or Desktop requires the corresponding independent capability.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures task_experience_granted_rule(task, desktop, task_allowed, desktop_allowed, result)))]
pub fn task_experience_granted(
    task: bool,
    desktop: bool,
    task_allowed: bool,
    desktop_allowed: bool,
) -> bool {
    (!task || task_allowed) && (!desktop || desktop_allowed)
}

// Rule — The held task set admits one more task only strictly below capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_task_capacity_rule(task_count, capacity, result)))]
pub fn lifecycle_task_capacity(task_count: usize, capacity: usize) -> bool {
    task_count < capacity
}

// Rule — Cancellation drain succeeds only after the completion signal was positively observed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_drain_result_rule(completed, result)))]
pub fn lifecycle_drain_result(completed: Option<bool>) -> bool {
    matches!(completed, Some(true))
}

// Rule — Image repository names contain only their original ASCII grammar, begin and end alphanumerically, are bounded, and have no consecutive slashes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures immutable_image_name_rule(name, result)))]
pub fn immutable_image_name(name: &[u8]) -> bool {
    if name.is_empty() || name.len() > 2_048 {
        return false;
    }
    if !image_ascii_alphanumeric(name[0]) || !image_ascii_alphanumeric(name[name.len() - 1]) {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        1 <= name.len() <= 2_048,
        0 <= i <= name.len(),
        image_alphanumeric(name@[0]),
        image_alphanumeric(name@[name.len() - 1]),
        forall|j: int| 0 <= j < i ==> image_name_byte(name@[j]),
        forall|j: int| 1 <= j < i ==> !(name@[j - 1] == 47 && #[trigger] name@[j] == 47),
        decreases name.len() - i,
    ))]
    while i < name.len() {
        let byte = name[i];
        if !image_ascii_alphanumeric(byte) && !matches!(byte, b'.' | b'_' | b'-' | b'/' | b':') {
            return false;
        }
        if i > 0 && name[i - 1] == b'/' && byte == b'/' {
            return false;
        }
        i += 1;
    }
    true
}

// Rule — An ASCII letter or decimal digit can appear at either end of a repository name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_ascii_alphanumeric_rule(byte, result)))]
pub fn image_ascii_alphanumeric(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z')
}


// Rule — An initial message or a title mode requests Task Home, and either desktop option requests Desktop.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_task_requirements_rule(message, title, desktop, machine, result)))]
pub fn lifecycle_task_requirements(message: bool, title: bool, desktop: bool, machine: bool) -> (bool, bool) {
    (message || title, desktop || machine)
}
