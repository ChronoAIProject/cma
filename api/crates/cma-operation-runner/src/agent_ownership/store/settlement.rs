//! Settle one transaction attempt from the store's own evidence.

use super::*;
use crate::agent_ownership::acquisition_rules::{attempt_step, AttemptEnd, AttemptStep};
use mongodb::error::Error;

// formal: core — Name the end that the commit reply proves and keep its error. | driver boundary | The kit separates a known abort from an unknown commit. | agent_ownership::acquisition_rules::attempt_step
pub(super) fn settle_commit(commit: CommitResolution<Error>) -> AttemptStep<Error> {
    attempt_step(commit_end(commit))
}

// formal: blocked — Carry the kit's commit resolution and its original error into the Runner's rules. | agent_ownership::store::settlement::tests::a_commit_reply_settles_its_attempt_once
pub(super) fn commit_end(commit: CommitResolution<Error>) -> AttemptEnd<Error> {
    match commit {
        CommitResolution::Committed => AttemptEnd::Committed,
        CommitResolution::Retry(error) => AttemptEnd::KnownAbort(error),
        CommitResolution::Unknown(error) => AttemptEnd::Unknown(error),
        CommitResolution::Failed(error) => AttemptEnd::Failed(error),
    }
}

/// The first error repeats the attempt and the second one refuses it.
// formal: core — Separate a known abort from every other failure before the commit and keep the error. | driver boundary | The kit reads the abort label. | agent_ownership::acquisition_rules::attempt_step
pub(super) fn settle_failure(error: Error) -> Result<Error, Error> {
    let end = if known_aborted(&error) {
        AttemptEnd::KnownAbort(error)
    } else {
        AttemptEnd::Failed(error)
    };
    match attempt_step(end) {
        AttemptStep::Repeat(error) => Ok(error),
        AttemptStep::Unavailable(error) => Err(error),
        AttemptStep::Finish => Err(Error::custom("a failed attempt cannot finish")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_commit_reply_settles_its_attempt_once() {
        let error = |text: &str| Error::custom(text.to_owned());
        let settled = |commit| match settle_commit(commit) {
            AttemptStep::Finish => "finish".to_owned(),
            AttemptStep::Repeat(error) => format!("repeat {error}"),
            AttemptStep::Unavailable(error) => format!("unavailable {error}"),
        };
        assert_eq!(settled(CommitResolution::Committed), "finish");
        let repeat = settled(CommitResolution::Retry(error("aborted")));
        assert!(repeat.starts_with("repeat ") && repeat.contains("aborted"));
        for commit in [CommitResolution::Unknown, CommitResolution::Failed] {
            let refused = settled(commit(error("lost reply")));
            assert!(refused.starts_with("unavailable ") && refused.contains("lost reply"));
        }
    }
}
