use super::{ProfileError, ProfileVisibility};
pub(super) use crate::rules::MAX_COMMAND_BYTES;
use crate::rules::{
    classify_profile_command, contains_heredoc_pair, first_heredoc_marker,
    heredoc_delimiter_bounds, heredoc_token_end, require_internal_profile_privacy,
    require_profile_command, HeredocLine, ProfileCommandKind,
};

// Open proof — Bind the line and token observations in contains_complete_heredoc to the byte classification and command admission rules.
pub fn validate_command(command: &str) -> Result<(), ProfileError> {
    let kind = classify_profile_command(command.as_bytes());
    let complete_heredoc =
        matches!(kind, Some(ProfileCommandKind::Multiline)) && contains_complete_heredoc(command);
    require_profile_command(
        kind,
        complete_heredoc,
        ProfileError::new("invalid_command", "commands"),
    )
}

// formal: core — Project the two visibility alternatives and return the typed profile refusal. | rules::require_internal_profile_privacy
pub(super) fn validate_internal_visibility(
    internal: bool,
    visibility: ProfileVisibility,
) -> Result<(), ProfileError> {
    require_internal_profile_privacy(
        internal,
        matches!(visibility, ProfileVisibility::Private),
        ProfileError::new("internal_profile_must_be_private", "visibility"),
    )
}

// Open proof — Bind Rust's str::lines (including CRLF) and the token projection to the proved ordered line-pair search.
fn contains_complete_heredoc(command: &str) -> bool {
    let lines: Vec<_> = command
        .lines()
        .map(|line| HeredocLine {
            text: line.as_bytes(),
            declaration: heredoc_declaration(line),
        })
        .collect();
    contains_heredoc_pair(&lines)
}

// Open proof — Bind Unicode trim_start and the strip-tabs prefix to the verified marker and token bounds.
fn heredoc_declaration(line: &str) -> Option<(&[u8], bool)> {
    let marker = first_heredoc_marker(line.as_bytes())?;
    let declaration = line[marker + 2..].trim_start();
    let (declaration, strip_tabs) = match declaration.strip_prefix('-') {
        Some(indented) => (indented.trim_start(), true),
        None => (declaration, false),
    };
    let declaration = declaration.as_bytes();
    let end = heredoc_token_end(declaration);
    if end == 0 {
        return None;
    }
    let token = &declaration[..end];
    let (start, end) = heredoc_delimiter_bounds(token);
    Some((&token[start..end], strip_tabs))
}

// formal: core — Validate the workspace name's original bytes and convert refusal to the historical field error. | rules::workspace_name
pub fn validate_workspace_name(name: &str) -> Result<(), ProfileError> {
    if crate::rules::workspace_name(name.as_bytes()) {
        Ok(())
    } else {
        Err(ProfileError::new("invalid_workspace_name", "name"))
    }
}

pub fn validate_commands(commands: &[String], maximum: usize) -> Result<(), ProfileError> {
    if commands.len() > maximum {
        return Err(ProfileError::new("too_many_commands", "commands"));
    }
    commands
        .iter()
        .try_for_each(|command| validate_command(command))
}
