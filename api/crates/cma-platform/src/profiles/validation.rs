use super::{ProfileError, ProfileVisibility};
pub(super) use crate::rules::MAX_COMMAND_BYTES;
use crate::rules::{
    classify_profile_command, require_internal_profile_privacy, require_profile_command,
    ProfileCommandKind,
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

// Open proof — Prove delimiter extraction and matching after std::str line and whitespace splitting.
fn contains_complete_heredoc(command: &str) -> bool {
    let lines: Vec<_> = command.lines().collect();
    lines.iter().enumerate().any(|(line_index, line)| {
        let Some(marker_index) = line.find("<<") else {
            return false;
        };
        let mut declaration = line[marker_index + 2..].trim_start();
        let strip_tabs = declaration.starts_with('-');
        if strip_tabs {
            declaration = declaration[1..].trim_start();
        }
        let Some(raw_delimiter) = declaration.split_ascii_whitespace().next() else {
            return false;
        };
        let delimiter = raw_delimiter
            .strip_prefix('\'')
            .and_then(|value| value.strip_suffix('\''))
            .or_else(|| {
                raw_delimiter
                    .strip_prefix('"')
                    .and_then(|value| value.strip_suffix('"'))
            })
            .unwrap_or(raw_delimiter);
        !delimiter.is_empty()
            && lines[line_index + 1..].iter().any(|line| {
                let candidate = if strip_tabs {
                    line.trim_start_matches('\t')
                } else {
                    line
                };
                candidate == delimiter
            })
    })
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
