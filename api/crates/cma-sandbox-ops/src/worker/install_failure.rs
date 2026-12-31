//! Install-command failures keep their command index and nothing else.
use super::{
    adapter_failure::adapter_failure, failure::WorkerFailure, failure_rules::first_command_token,
};
use layer3_adapter::AdapterError;

// formal: blocked — Parse the first proved command token using the existing String and integer library functions; emit only the command number | failure_worker::install_failure_rule
pub fn install_failure(error: AdapterError) -> WorkerFailure {
    match error {
        AdapterError::Rejected(detail) => {
            let tokens = detail.split_whitespace().collect::<Vec<_>>();
            let command = first_command_token(&tokens).and_then(|index| {
                tokens[index]
                    .trim_matches(|c: char| !c.is_ascii_digit())
                    .parse()
                    .ok()
            });
            command.map_or_else(
                || WorkerFailure::terminal_validation("sandbox install command failed"),
                |index: u32| {
                    WorkerFailure::terminal_validation(&format!(
                        "sandbox install command {index} failed"
                    ))
                },
            )
        }
        other => adapter_failure(other),
    }
}
