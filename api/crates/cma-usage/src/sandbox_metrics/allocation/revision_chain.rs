#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revision_chain_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RevisionChain {
    pub last: Option<u64>,
    pub contiguous: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl RevisionChain {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures empty_chain(result)))]
    pub fn new() -> Self {
        Self {
            last: None,
            contiguous: true,
        }
    }

    /// Count in-window zero-duration observations for revision continuity.
    /// Use the same strict time bounds as the raw ledger query.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
        observed_revision(self, from, to, started_at, ended_at, revision, result),
    ))]
    pub fn observe(
        self,
        from: u64,
        to: u64,
        started_at: u64,
        ended_at: u64,
        revision: u64,
    ) -> Self {
        if from >= to || started_at > ended_at || ended_at <= from || started_at >= to {
            return self;
        }
        let follows = match self.last {
            None => true,
            Some(last) => last.checked_add(1) == Some(revision),
        };
        Self {
            last: Some(revision),
            contiguous: self.contiguous && follows,
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
        complete_coverage(self, unknown_seconds, result),
    ))]
    pub fn complete(self, unknown_seconds: u64) -> bool {
        self.contiguous && unknown_seconds == 0
    }
}
