verus! {

pub open spec fn archive_source_open_rule(
    digests: (&str, &str), revisions: (u64, u64), status: SandboxStatus, gated: bool, open: bool,
) -> bool {
    open == (digests.0@ == digests.1@ && revisions.0 == revisions.1 && status is Retiring && !gated)
}

pub open spec fn archive_evidence_next_rule(kept: Option<bool>, tried: bool, next: ArchiveEvidenceNext) -> bool {
    &&& next is Kept <==> kept == Some(true)
    &&& next is Write <==> kept is None && !tried
}

pub open spec fn archive_release_next_rule(same: Option<bool>, evidence: bool, next: ArchiveReleaseNext) -> bool {
    match next {
        ArchiveReleaseNext::Replay => same == Some(true) && !evidence,
        ArchiveReleaseNext::ProveReplay => same == Some(true) && evidence,
        ArchiveReleaseNext::Release => same is None,
        ArchiveReleaseNext::Refuse => same == Some(false),
    }
}

pub open spec fn archive_successor_rule(capturing: bool, revision: u64, next: Option<u64>) -> bool {
    match next {
        Some(next) => !capturing && next == revision + 1,
        None => capturing || revision + 1 > u64::MAX,
    }
}

pub open spec fn archive_commit_seen_rule<E, T>(
    end: &CommitResolution<E>, at: Option<T>, seen: CommitObservation<T>,
) -> bool {
    match end {
        CommitResolution::Committed => seen is Acknowledged,
        CommitResolution::Unknown(_) => seen == CommitObservation::Ambiguous(at),
        CommitResolution::Retry(_) => seen is Rejected,
        CommitResolution::Failed(_) => seen is Rejected,
    }
}

}
