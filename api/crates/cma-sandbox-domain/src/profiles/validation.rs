use super::common::ProfileError;
use super::heredoc::heredoc_declaration;
pub use super::rules::MAX_COMMAND_BYTES;
use super::rules::{contains_heredoc_pair, require_raw_profile_command, workspace_name, HeredocLine};

// formal: core — Classify the original bytes and inspect the here-document only for valid multiline commands. | profiles::rules::require_raw_profile_command
pub fn validate_command(command: &str) -> Result<(), ProfileError> {
    require_raw_profile_command(
        command.as_bytes(),
        || contains_complete_heredoc(command),
        ProfileError::new("invalid_command", "commands"),
    )
}

// Open proof — Bind Rust's str::lines (including CRLF) and the token projection to the proved ordered line-pair search.
fn contains_complete_heredoc(command: &str) -> bool {
    let lines: Vec<_> = command
        .lines()
        .map(|line| HeredocLine {
            text: line.as_bytes(),
            declaration: heredoc_declaration(line.as_bytes()),
        })
        .collect();
    contains_heredoc_pair(&lines)
}

// formal: core — Validate the workspace name's original bytes and convert refusal to the historical field error. | rules::workspace_name
pub fn validate_workspace_name(name: &str) -> Result<(), ProfileError> {
    if workspace_name(name.as_bytes()) {
        Ok(())
    } else {
        Err(ProfileError::new("invalid_workspace_name", "name"))
    }
}

// formal: core — Check the stored command count and return the first command refusal in input order. | profiles::rules::require_profile_command_batch
pub(super) fn validate_commands(commands: &[String], maximum: usize) -> Result<(), ProfileError> {
    super::rules::require_profile_command_batch(
        commands,
        maximum,
        ProfileError::new("too_many_commands", "commands"),
        ProfileError::new("invalid_command", "commands"),
        |command: &String| validate_command(command).is_ok(),
    )
}
