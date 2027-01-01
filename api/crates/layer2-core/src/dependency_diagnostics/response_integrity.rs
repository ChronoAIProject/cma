//! Record only the first rejected proof within a stream refresh. Never log
//! a store error string, source data, or a build machine's absolute path.
use std::{cell::Cell, future::Future, panic::Location};

use cma_sandbox_domain::dependency_diagnostics::{keep_first, response_integrity::bare_file_name};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Branch {
    Generation,
    MemoOpen,
    DirectOpen,
    LegacyWindow,
    LegacyPrefix,
    HeadRegressed,
    HeadIncompatible,
    AdvanceUnproved,
    Snapshot,
    SourcePoints,
    Segment,
    Index,
    Checkpoint,
    LogRead,
    OutputRead,
    Projection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rejection {
    pub branch: Branch,
    pub file: &'static str,
    pub line: u32,
}

tokio::task_local! {
    static FIRST: Cell<Option<Rejection>>;
}

// formal: no decision — Run the refresh with an empty record.
pub async fn scope<F: Future>(future: F) -> F::Output {
    FIRST.scope(Cell::new(None), future).await
}

impl Branch {
    // formal: core — Keep the first rejection of the refresh. | cma_sandbox_domain::dependency_diagnostics::keep_first
    #[track_caller]
    pub fn record(self) {
        let rejection = Rejection::at(self, Location::caller());
        let _ = FIRST.try_with(|first| first.set(Some(keep_first(first.get(), rejection))));
    }
}

impl Rejection {
    // formal: core — Name the source file without its path. | cma_sandbox_domain::dependency_diagnostics::response_integrity::bare_file_name
    fn at(branch: Branch, location: &'static Location<'static>) -> Self {
        let name = location.file().rsplit(['/', '\\']).next();
        Self {
            branch,
            file: bare_file_name(name.unwrap_or_default()),
            line: location.line(),
        }
    }
}

// formal: no decision — Take the rejection of the running refresh out of its record.
pub fn take() -> Option<Rejection> {
    FIRST.try_with(Cell::take).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn first_proof_is_isolated_between_streams_and_attempts() {
        async fn stream(branch: Branch) {
            scope(async {
                assert!(take().is_none());
                let line = line!() + 1;
                branch.record();
                tokio::task::yield_now().await;
                Branch::LogRead.record();
                let site = take().unwrap();
                assert_eq!(site.branch, branch);
                assert_eq!(site.file, "response_integrity.rs");
                assert_eq!(site.line, line);
                assert!(take().is_none());
                Branch::Projection.record();
                assert_eq!(take().unwrap().branch, Branch::Projection);
                branch.record();
            })
            .await;
        }
        tokio::join!(stream(Branch::Checkpoint), stream(Branch::SourcePoints));
        Branch::Index.record();
        assert!(take().is_none());
    }
}
