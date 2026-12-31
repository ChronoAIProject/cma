verus! {
    pub open spec fn writer_evidence_position_rule(position: LegacyPosition, through: u64, allowed: bool) -> bool {
        allowed == match position {
            LegacyPosition::Message { sequence, turn, agent_role } =>
                (1 <= sequence <= through && 1 <= turn <= through) && (agent_role ==> turn < sequence),
            LegacyPosition::Queued { sequence, consumed_by } => 1 <= sequence <= through
                && (consumed_by matches Some(turn) ==> sequence < turn <= through),
            LegacyPosition::Approval { epoch, request, turn } => epoch <= through
                && (request matches Some(seq) ==> epoch < seq <= through)
                && (turn matches Some(seq) ==> 1 <= seq <= through),
            LegacyPosition::Operation { origin, sequence } => 1 <= origin <= sequence <= through,
        }
    }
}
