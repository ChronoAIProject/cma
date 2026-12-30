//! Record only the first rejected proof within a stream refresh. Never log
//! a store error string, source data, or a build machine's absolute path.
use std::{cell::Cell, future::Future, panic::Location};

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

pub async fn scope<F: Future>(future: F) -> F::Output {
    FIRST.scope(Cell::new(None), future).await
}

impl Branch {
    #[track_caller]
    pub fn record(self) {
        let location = Location::caller();
        let _ = FIRST.try_with(|first| {
            if first.get().is_none() {
                first.set(Some(Rejection {
                    branch: self,
                    file: location
                        .file()
                        .rsplit(['/', '\\'])
                        .next()
                        .unwrap_or_default(),
                    line: location.line(),
                }));
            }
        });
    }
}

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
