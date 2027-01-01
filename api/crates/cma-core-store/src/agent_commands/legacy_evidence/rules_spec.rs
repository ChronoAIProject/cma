verus! {
    pub open spec fn log_prefix_rule(place: DispatchPlace, published: Option<PublishedLog>, proven: Option<bool>, step: PrefixStep) -> bool {
        let skips = place.message && !place.first_message && place.operation + 1 == place.turn && place.operation <= place.last_seq;
        let written_here = published matches Some(log) && !log.segmented && log.same_agent;
        &&& step == PrefixStep::Suffix <==> skips && (written_here || proven == Some(true))
        &&& step == PrefixStep::Prove <==> skips && !written_here && proven is None
    }

    pub open spec fn dispatch_contradiction_rule(entry: EvidenceEntry<'_>, dispatch: SentDispatch<'_>, contradicts: bool) -> bool {
        let own_dispatch = {
            &&& entry.appended_at@ == dispatch.fenced_at@
            &&& entry.delivery matches Some(delivery) && delivery.operation == entry.sequence
                && delivery.kind@ == dispatch.kind@ && delivery.state is DispatchFenced
        };
        let own_turn = dispatch.origin matches Some(origin) ==> {
            &&& entry.turn_start matches Some(start) && start.turn == entry.sequence
                && (start.origin matches Some(stored) && stored@ == origin@)
        };
        contradicts <==> {
            ||| entry.sequence == dispatch.operation && !own_dispatch
            ||| entry.sequence == dispatch.turn && !own_turn
        }
    }

    pub open spec fn evidence_fold_step_rule(contradicted: bool, unusable: bool, contradicts: bool, step: FoldStep) -> bool {
        &&& step == FoldStep::Contradict <==> contradicts && !contradicted
        &&& step == FoldStep::Observe <==> !contradicts && !contradicted && !unusable
    }

    pub open spec fn evidence_fold_outcome_rule(contradiction: Option<u64>, unusable: bool, outcome: FoldOutcome) -> bool {
        outcome == match contradiction {
            Some(sequence) => FoldOutcome::Contradiction(sequence),
            None => if unusable { FoldOutcome::Unreadable } else { FoldOutcome::Evidence },
        }
    }

    pub open spec fn log_suffix_rule(expected: Option<u64>, found: Option<u64>, continues: bool) -> bool {
        continues <==> expected == found
    }

    pub open spec fn evidence_failure_rule(failure: LogFailure, whole_log: bool, result: EvidenceFailure) -> bool {
        result == match failure {
            LogFailure::Capacity => EvidenceFailure::CapacityBlock,
            LogFailure::NotFound => EvidenceFailure::MissingBlock,
            LogFailure::Gap => if whole_log { EvidenceFailure::MissingBlock } else { EvidenceFailure::Conflict },
            LogFailure::Conflict => EvidenceFailure::Conflict,
            LogFailure::Corrupt => EvidenceFailure::UnreadableBlock,
            LogFailure::Other => EvidenceFailure::Unavailable,
        }
    }

    pub open spec fn damaged_evidence_rule(corrupt: bool, blocks: bool) -> bool {
        blocks <==> corrupt
    }
}
