use cma_conversation_domain::command_preparation_error::CommandPreparationError;
use cma_sandbox_domain::command_failure_code::CommandFailureCode;

#[test]
fn preparation_errors_keep_the_original_text_and_rejection() {
    use crate::command_preparation_error::CommandPreparationError;
    use ::*;

    for (error, expected) in [
        (
            AuthorityUnavailable,
            "revival authority is temporarily unavailable",
        ),
        (
            StateChanged,
            "command or lifecycle state changed; recheck current authority",
        ),
        (
            DependencyUnavailable,
            "revival dependency is temporarily unavailable",
        ),
        (TimedOut, "command preparation exceeded its IO bound"),
        (
            Rejected(CommandFailureCode::ConnectionsRequired),
            "command preparation refused: ConnectionsRequired",
        ),
        (
            Rejected(CommandFailureCode::AuthorityRevoked),
            "command preparation refused: AuthorityRevoked",
        ),
    ] {
        assert_eq!(error.to_string(), expected);
    }
}
