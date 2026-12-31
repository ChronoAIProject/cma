verus! {

#[verifier::prophetic]
pub open spec fn staged_publication_source_rule<'a, V, F: Fn(&'a V, &'a V) -> bool>(
    format: PointFormat, staged: &'a V, captured: &'a V, equal: F, current: bool,
) -> bool {
    if format is Legacy { equal.ensures((staged, captured), current) } else { !current }
}

pub open spec fn staged_generation_rule(fence: i64, generation: Option<u64>) -> bool {
    match generation {
        Some(generation) => fence > 0 && generation == fence,
        None => fence <= 0,
    }
}

pub open spec fn staged_renewal_rule(sequence: u64, renews: bool) -> bool {
    renews == (sequence % 64 == 0)
}

pub open spec fn staged_commit_rule<E>(outcome: &CommitResolution<E>, settled: StagedCommit) -> bool {
    &&& (settled is Renewed <==> *outcome is Committed)
    &&& (settled is Unresolved <==> *outcome is Unknown)
}

}
