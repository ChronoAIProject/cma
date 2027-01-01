verus! {
    pub open spec fn log_prefix_rule(place: DispatchPlace, published: Option<PublishedLog>, proven: Option<bool>, step: PrefixStep) -> bool {
        let skips = place.message && !place.first_message && place.operation + 1 == place.turn && place.operation <= place.last_seq;
        let written_here = published matches Some(log) && !log.segmented && log.same_agent;
        &&& step == PrefixStep::Suffix <==> skips && (written_here || proven == Some(true))
        &&& step == PrefixStep::Prove <==> skips && !written_here && proven is None
    }

    pub open spec fn dispatch_contradiction_rule(
        sequence: u64, operation: u64, turn: u64, same_dispatch: bool, own_turn: Option<bool>, contradicts: bool,
    ) -> bool {
        contradicts <==> sequence == operation && !same_dispatch || sequence == turn && own_turn == Some(false)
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
