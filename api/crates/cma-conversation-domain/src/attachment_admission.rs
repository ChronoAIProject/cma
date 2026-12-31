//! Which uploaded files an Agent's environment accepts.

use crate::lifecycle_states::AgentState;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("attachment_admission_spec.rs");

/// The most bytes in one uploaded file.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;

// Rule — An uploaded file has at most 20 MiB.
#[cfg_attr(verus_keep_ghost, verus_spec(fits =>
    ensures attachment_size_rule(bytes, fits),
))]
pub fn attachment_fits(bytes: usize) -> bool {
    bytes <= MAX_ATTACHMENT_BYTES
}

// Rule — An upload key has 1 to 255 bytes, each a visible ASCII character without spaces.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures attachment_key_rule(key, valid)))]
pub fn valid_attachment_key(key: &str) -> bool {
    let bytes = key.as_bytes();
    if bytes.is_empty() || bytes.len() > 255 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes@ == key.spec_bytes(),
            index <= bytes.len(),
            forall |i: int| 0 <= i < index ==> 0x21 <= #[trigger] bytes@[i] <= 0x7e,
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        if !matches!(bytes[index], 0x21..=0x7e) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A retained attachment ID is `att_` and 64 lowercase hexadecimal digits.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures attachment_id_rule(id, valid)))]
pub fn valid_attachment_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() != 68
        || bytes[0] != b'a'
        || bytes[1] != b't'
        || bytes[2] != b't'
        || bytes[3] != b'_'
    {
        return false;
    }
    let mut index = 4;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes@ == id.spec_bytes(),
            4 <= index <= bytes.len(),
            forall |i: int| 4 <= i < index ==> attachment_digit(#[trigger] bytes@[i]),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        if !matches!(bytes[index], b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A media type has at most 127 bytes and one slash between two nonempty names of permitted ASCII characters.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures media_type_rule(value, valid)))]
pub fn valid_attachment_media_type(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() > 127 {
        return false;
    }
    let mut slash: Option<usize> = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes@ == value.spec_bytes(),
            index <= bytes.len(),
            media_type_prefix(bytes@, index as int, slash),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'/' {
            if slash.is_some() || index == 0 || index + 1 == bytes.len() {
                return false;
            }
            slash = Some(index);
        } else if !matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'!' | b'#' | b'$' | b'&' | b'^' | b'_' | b'.' | b'+' | b'-')
        {
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if let Some(at) = slash {
            assert(media_type_split(value.spec_bytes(), at as int));
        }
    }
    slash.is_some()
}

// Rule — An upload needs a Sandbox that accepts work, a ready worktree and Workspace, and a ready, working or waiting Agent that is not ending.
#[cfg_attr(verus_keep_ghost, verus_spec(ready =>
    ensures attachment_target_rule(sandbox, workspace, worktree, agent, ending, ready),
))]
pub fn attachment_target_is_ready(
    sandbox: bool,
    workspace: bool,
    worktree: bool,
    agent: AgentState,
    ending: bool,
) -> bool {
    sandbox
        && workspace
        && worktree
        && !ending
        && matches!(
            agent,
            AgentState::Ready | AgentState::Working | AgentState::WaitingApproval
        )
}

// Rule — An upload needs the recorded boot of a runtime that is installed, has its credential and is not restoring.
#[cfg_attr(verus_keep_ghost, verus_spec(ready =>
    ensures attachment_runtime_rule(same_boot, installed, credential, restoring, ready),
))]
pub fn attachment_runtime_is_ready(
    same_boot: bool,
    installed: bool,
    credential: bool,
    restoring: bool,
) -> bool {
    same_boot && installed && credential && !restoring
}
