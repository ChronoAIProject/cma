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

}
