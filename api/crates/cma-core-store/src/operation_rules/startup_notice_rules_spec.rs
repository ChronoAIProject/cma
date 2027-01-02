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

}
