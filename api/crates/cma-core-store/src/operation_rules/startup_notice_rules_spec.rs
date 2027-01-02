use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn startup_notice_log_rule<Entry, Kind>(
    facts: &NoticeLog<'_, Entry, Kind>, step: NoticeLogStep<'_, Entry, Kind>,
) -> bool {
    let witness_matches = facts.witness_digest matches Some(digest)
        && digest@ == facts.expected_digest@;
    let position = match facts.witness_sequence {
        Some(value) if value > 0 && value as int <= facts.log_head as int => Some(value as u64),
        _ => None,
    };
    if !witness_matches || position is None {
        step is Refused
    } else {
        let sequence = position->Some_0;
        match facts.segmented {
            None => step == NoticeLogStep::ReadSegments { after: (sequence - 1) as u64, through: sequence },
            Some(None) if facts.legacy is None => step == NoticeLogStep::ReadLegacy(sequence),
            Some(segmented) => {
                let found = match segmented {
                    Some(entries) => if entries@.len() == 0 { None } else { Some(entries@[0]) },
                    None => match facts.legacy {
                        Some(Some(entry)) => Some(*entry),
                        _ => None,
                    },
                };
                match (found, facts.entry) {
                    (None, _) => step is Refused,
                    (Some(expected), None) => step matches NoticeLogStep::Inspect(entry) && *entry == expected,
                    (Some(_), Some(entry)) => match entry.sign_in_kind {
                        Some(kind) if entry.agent@ == facts.expected_agent@ && entry.sequence == sequence =>
                            match facts.entry_digest {
                                None => step == NoticeLogStep::Digest(kind),
                                Some(digest) => if digest@ == facts.expected_digest@ {
                                    step is Recorded
                                } else {
                                    step is Refused
                                },
                            },
                        _ => step is Refused,
                    },
                }
            },
        }
    }
}


pub open spec fn startup_notice_revision_rule(
    operation: &str, origin: u64, revision: u64, log_head: u64, numbers: NoticeRevision<'_>,
) -> bool {
    let end = i64::MAX as int;
    if revision as int > end {
        numbers is InvalidPrior
    } else if revision as int == end {
        numbers is RevisionOverflow
    } else if log_head as int > end {
        numbers is InvalidHead
    } else if log_head as int == end {
        numbers is SequenceOverflow
    } else if origin as int > end {
        numbers is InvalidOrigin
    } else {
        numbers matches NoticeRevision::Numbered { operation: key, origin: initial, prior, revision: next, sequence }
            && key@ == operation@ && initial as int == origin as int
            && prior as int == revision as int
            && next as int == revision as int + 1
            && sequence as int == log_head as int + 1
    }
}

pub open spec fn startup_notice_open_digest_rule(stored: Option<&str>, expected: &str, matches: bool) -> bool {
    matches == (stored matches Some(digest) && digest@ == expected@)
}

pub open spec fn startup_notice_claim_coordinate_rule(coordinate: NoticeClaimCoordinate<'_>, matches: bool) -> bool {
    matches == match coordinate {
        NoticeClaimCoordinate::Operation { stored, expected } => stored matches Some(operation) && operation@ == expected@,
        NoticeClaimCoordinate::Revision { stored, expected } => stored == Some(expected),
    }
}

}
