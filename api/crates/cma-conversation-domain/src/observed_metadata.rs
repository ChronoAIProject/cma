//! Which metadata of a running conversation an Agent keeps.

use crate::title_sanitize::title_control;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observed_metadata_spec.rs");

/// Where a description of the task comes from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DescriptionOrigin {
    Unknown,
    /// The runtime named the task.
    Title,
    /// The start of a prompt.
    Preview,
}

/// The prompt that a preview was taken from, compared with the setup message.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewedPrompt {
    /// The prompt of the running turn. Otherwise it is the first prompt of the conversation.
    pub current: bool,
    pub same_text: bool,
}

// Rule — A working directory is an absolute path of at most 4096 UTF-8 bytes without a control character.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures observed_directory_rule(path, valid),
))]
pub fn valid_observed_directory(path: &str) -> bool {
    let absolute = match path.chars().next() {
        Some(first) => first == '/',
        None => false,
    };
    absolute
        && path.as_bytes().len() <= 4096
        && !path.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(found: bool =>
                ensures found == observed_control(character),
            ))]
            |character: char| title_control(character),
        )
}

// Rule — A description has a visible character, fits 4096 UTF-8 bytes and has no control character.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures observed_description_rule(text, valid),
))]
pub fn valid_observed_description(text: &str) -> bool {
    text.as_bytes().len() <= 4096
        && text.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(visible: bool =>
                ensures visible == !character.is_whitespace(),
            ))]
            |character: char| !character.is_whitespace(),
        )
        && !text.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(found: bool =>
                ensures found == observed_control(character),
            ))]
            |character: char| title_control(character),
        )
}

// Rule — A usage report names its turn with 1 to 256 UTF-8 bytes without a control character.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures observed_turn_rule(id, valid),
))]
pub fn valid_observed_turn(id: &str) -> bool {
    (1..=256).contains(&id.as_bytes().len())
        && !id.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(found: bool =>
                ensures found == observed_control(character),
            ))]
            |character: char| title_control(character),
        )
}

// Rule — A runtime title always replaces the description. Anything else replaces it only while the Agent has neither a title nor the preview of a real task.
#[cfg_attr(verus_keep_ghost, verus_spec(replaces =>
    ensures replaced_description_rule(held, held_setup, next, replaces),
))]
pub fn replaces_description(
    held: DescriptionOrigin,
    held_setup: bool,
    next: DescriptionOrigin,
) -> bool {
    let has_task = match held {
        DescriptionOrigin::Title => true,
        DescriptionOrigin::Preview => !held_setup,
        DescriptionOrigin::Unknown => false,
    };
    !has_task || matches!(next, DescriptionOrigin::Title)
}

// Rule — A preview belongs to the setup when it repeats a known setup preview without naming its prompt, or when its prompt has the text of the started setup message. A prompt of the running turn must also be that turn.
#[cfg_attr(verus_keep_ghost, verus_spec(is_setup =>
    ensures setup_preview_rule(origin, repeated, prompt, setup_turn, active, is_setup),
))]
pub fn is_setup_preview(
    origin: DescriptionOrigin,
    repeated: bool,
    prompt: Option<PreviewedPrompt>,
    setup_turn: Option<u64>,
    active: Option<u64>,
) -> bool {
    let from_setup = match (prompt, setup_turn) {
        (None, _) => repeated,
        (Some(_), None) => false,
        (Some(prompt), Some(setup)) => {
            let in_turn = match active {
                Some(active) => active == setup,
                None => false,
            };
            prompt.same_text && (!prompt.current || in_turn)
        }
    };
    matches!(origin, DescriptionOrigin::Preview) && from_setup
}
