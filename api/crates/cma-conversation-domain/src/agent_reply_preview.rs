#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_reply_preview_spec.rs");

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentReplyPreview {
    Ready {
        source_through_seq: u64,
        reply: AssistantReplyPreview,
    },
    None {
        source_through_seq: u64,
    },
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssistantReplyPreview {
    pub text: String,
    pub truncated: bool,
    pub message_sequence: u64,
    pub turn_sequence: u64,
    pub appended_at: String,
}

// formal: core — Fold the scalar action over the input, appending only the planned space and scalar. | agent_reply_preview::reply_preview_step
pub fn normalize_reply_preview(content: &str) -> Option<(String, bool)> {
    let mut text = String::new();
    let mut count = 0;
    let mut space = false;
    for c in content.chars() {
        match reply_preview_step(c, count, space) {
            ReplyPreviewStep::Whitespace { pending_space } => space = pending_space,
            ReplyPreviewStep::Ignore => {}
            ReplyPreviewStep::Truncate => {
                let length = text.len();
                return finish_reply_preview(text, length, true);
            }
            ReplyPreviewStep::Append { leading_space } => {
                if leading_space {
                    text.push(' ');
                    count += 1;
                }
                text.push(c);
                count += 1;
                space = false;
            }
        }
    }
    let length = text.len();
    finish_reply_preview(text, length, false)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyPreviewStep {
    Whitespace { pending_space: bool },
    Ignore,
    Truncate,
    Append { leading_space: bool },
}

// Rule — Collapse whitespace, ignore hidden scalars and include a visible scalar only if it and its pending space fit.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures reply_preview_step_rule(character, count, pending_space, step)))]
pub fn reply_preview_step(character: char, count: usize, pending_space: bool) -> ReplyPreviewStep {
    if character.is_whitespace() {
        return ReplyPreviewStep::Whitespace {
            pending_space: count != 0,
        };
    }
    // Rust core's char::is_control in char/methods.rs uses Unicode's stable Cc ranges.
    let point = character as u32;
    if matches!(point, 0..=0x1f | 0x7f..=0x9f | 0x202a..=0x202e | 0x2066..=0x2069) {
        return ReplyPreviewStep::Ignore;
    }
    let limit = if pending_space { 239 } else { 240 };
    if count >= limit {
        ReplyPreviewStep::Truncate
    } else {
        ReplyPreviewStep::Append {
            leading_space: pending_space,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(preview => ensures finish_reply_preview_rule(text, length, truncated, preview)))]
pub fn finish_reply_preview<T>(text: T, length: usize, truncated: bool) -> Option<(T, bool)> {
    if truncated || length != 0 {
        Some((text, truncated))
    } else {
        None
    }
}
