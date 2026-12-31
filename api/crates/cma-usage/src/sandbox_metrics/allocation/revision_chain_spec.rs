verus! {

pub open spec fn empty_chain(chain: RevisionChain) -> bool {
    chain.last is None && chain.contiguous
}

pub open spec fn observed_revision(
    before: RevisionChain,
    from: u64,
    to: u64,
    start: u64,
    end: u64,
    revision: u64,
    after: RevisionChain,
) -> bool {
    let selected = from < to && start <= end && from < end && start < to;
    let next = before.last is None || revision as int == before.last.unwrap() as int + 1;
    &&& after.last == if selected { Some(revision) } else { before.last }
    &&& after.contiguous == (before.contiguous && (!selected || next))
}

pub open spec fn complete_coverage(chain: RevisionChain, unknown_seconds: u64, result: bool) -> bool {
    result <==> chain.contiguous && unknown_seconds == 0
}

pub open spec fn covers_prefix(chain: RevisionChain, revisions: Seq<u64>) -> bool {
    &&& chain.last == if revisions.len() == 0 { None } else { Some(revisions.last()) }
    &&& chain.contiguous == (forall|i: int| #![trigger revisions[i]]
        0 <= i < revisions.len() ==> revisions[i] as int == revisions[0] as int + i)
}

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
