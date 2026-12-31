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
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            /// A selected observation extends the prefix. Its zero-duration case has the
            /// same revision guarantee as an interval that contributes allocation.
            pub proof fn extend_covered_prefix(
                before: RevisionChain,
                revisions: Seq<u64>,
                from: u64,
                to: u64,
                start: u64,
                end: u64,
                revision: u64,
                after: RevisionChain,
            )
                requires
                    covers_prefix(before, revisions),
                    from < to && start <= end && from < end && start < to,
                    observed_revision(before, from, to, start, end, revision, after),
                ensures
                    covers_prefix(after, revisions.push(revision)),
            {
                let extended = revisions.push(revision);
                let last = revisions.len() as int;
                if last == 0 {
                    assert(extended[0] == revision);
                } else {
                    assert(extended[0] == revisions[0]);
                    assert(extended[last] == revision);
                    assert(extended[last - 1] == revisions.last());
                    if after.contiguous {
                        assert(revisions[last - 1] as int == revisions[0] as int + last - 1);
                        assert forall|i: int| #![trigger extended[i]]
                            0 <= i < extended.len() implies extended[i] as int == extended[0] as int + i by {
                            if i < last {
                                assert(extended[i] == revisions[i]);
                            }
                        }
                    }
                    if forall|i: int| #![trigger extended[i]]
                        0 <= i < extended.len() ==> extended[i] as int == extended[0] as int + i {
                        assert forall|i: int| #![trigger revisions[i]]
                            0 <= i < revisions.len() implies revisions[i] as int == revisions[0] as int + i by {
                            assert(extended[i] == revisions[i]);
                        }
                        assert(revision as int == revisions.last() as int + 1);
                    }
                }
            }
        }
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
